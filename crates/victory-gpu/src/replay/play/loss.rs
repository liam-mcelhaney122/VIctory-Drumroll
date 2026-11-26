//! Why a replay lost the card: the reason the system gives, and with
//! `--breadcrumbs` the lists that did not finish, each with the command it
//! stopped at and the pipeline that command runs.
//!
//! Without this a lost device was one line ("the GPU device instance has
//! been suspended") whether a dispatch ran for seconds, a shader read past
//! a heap, or the capture did not fit the card's memory.

use super::*;

/// What the system calls the reason a device is gone.
pub(super) fn reason_name(code: u32) -> &'static str {
    match code {
        0x887A_0005 => "removed: the system took the device away (out of memory, or a fault it does not name)",
        0x887A_0006 => "hung: a command ran too long and Windows reset the card",
        0x887A_0007 => "reset: another program's command made Windows reset the card",
        0x887A_0020 => "the driver failed inside",
        0x887A_0001 => "an invalid call",
        0x8007_000E => "out of memory",
        _ => "a reason with no name here",
    }
}

/// Whether a breadcrumb is of a command that runs a pipeline: the replay
/// records one such call for each such command of the capture.
fn runs_shaders(op: i32) -> bool {
    [
        D3D12_AUTO_BREADCRUMB_OP_DRAWINSTANCED,
        D3D12_AUTO_BREADCRUMB_OP_DRAWINDEXEDINSTANCED,
        D3D12_AUTO_BREADCRUMB_OP_EXECUTEINDIRECT,
        D3D12_AUTO_BREADCRUMB_OP_DISPATCH,
        D3D12_AUTO_BREADCRUMB_OP_DISPATCHMESH,
    ]
    .iter()
    .any(|o| o.0 == op)
}

/// Of a list whose breadcrumbs are `history`, `done` of them completed: how
/// many pipeline-running commands completed, and whether the first command
/// that did not complete is one (then it is the one of that number, counted
/// from 0; else the list stopped between that one and the one before).
pub(super) fn stopped_run(history: &[i32], done: usize) -> (usize, bool) {
    let done = done.min(history.len());
    let completed = history[..done].iter().filter(|&&op| runs_shaders(op)).count();
    (completed, history.get(done).is_some_and(|&op| runs_shaders(op)))
}

impl Player {
    /// For an error's text: why the device is gone (nothing when it is not),
    /// and what the system kept of the lists in `sent`.
    pub(super) fn loss(&self, sent: Option<&Sends>) -> String {
        // SAFETY: a query of our device.
        let Err(reason) = (unsafe { self.device.GetDeviceRemovedReason() }) else {
            return String::new();
        };
        let code = reason.code().0 as u32;
        let mut text = format!("; the device is gone: {code:#010x}, {}", reason_name(code));
        if let Some([budget, used, pc]) = self.memory() {
            text.push_str(&format!("; {used} MB of the card's memory used of a budget of {budget} MB, {pc} MB of the PC's"));
        }
        // (with --debug-layer: what the call was that the system refused)
        if let Some(q) = &self.info {
            for message in debug_messages(q).into_iter().take(8) {
                text.push_str("; ");
                text.push_str(&message);
            }
        }
        let Ok(dred) = self.device.cast::<ID3D12DeviceRemovedExtendedData1>() else {
            return text;
        };
        // SAFETY: the outputs are the runtime's, valid while the device
        // lives; nodes are walked as linked, histories have their counts.
        unsafe {
            if let Ok(fault) = dred.GetPageFaultAllocationOutput1()
                && fault.PageFaultVA != 0
            {
                text.push_str(&format!("; page fault at {:#x}", fault.PageFaultVA));
                for (what, head) in [
                    ("inside", fault.pHeadExistingAllocationNode),
                    ("inside freed", fault.pHeadRecentFreedAllocationNode),
                ] {
                    let mut names = Vec::new();
                    let mut node = head;
                    while let Some(n) = node.as_ref()
                        && names.len() < 8
                    {
                        let name = if n.ObjectNameW.is_null() {
                            "unnamed".to_owned()
                        } else {
                            n.ObjectNameW.to_string().unwrap_or_default()
                        };
                        names.push(format!("{name} (type {})", n.AllocationType.0));
                        node = n.pNext;
                    }
                    if !names.is_empty() {
                        text.push_str(&format!("; {what} {names:?}"));
                    }
                }
            }
            let crumbs = match dred.GetAutoBreadcrumbsOutput() {
                Ok(crumbs) => crumbs,
                Err(_) => {
                    text.push_str("; no breadcrumbs (run with --breadcrumbs for the command it stopped at)");
                    return text;
                }
            };
            let lists: Vec<&Built> = sent
                .iter()
                .flat_map(|s| &s.steps)
                .flat_map(|(delta, lists)| delta.iter().chain(lists))
                .collect();
            let mut node = crumbs.pHeadAutoBreadcrumbNode;
            let mut shown = 0;
            while let Some(p) = node.as_ref() {
                node = p.pNext;
                let done = p.pLastBreadcrumbValue.as_ref().copied().unwrap_or(0);
                if done >= p.BreadcrumbCount || p.pCommandHistory.is_null() {
                    continue;
                }
                let history: Vec<i32> =
                    std::slice::from_raw_parts(p.pCommandHistory, p.BreadcrumbCount as usize).iter().map(|op| op.0).collect();
                let raw = p.pCommandList.as_ref().map(|l| l.as_raw());
                let built = lists.iter().find(|b| Some(b.list.as_raw()) == raw);
                let name = match built {
                    Some(b) => b.label.clone(),
                    None if !p.pCommandListDebugNameW.is_null() => p.pCommandListDebugNameW.to_string().unwrap_or_default(),
                    None => "a list of the replay's own".to_owned(),
                };
                // A list that never started says nothing of where the fault is.
                if done == 0 && shown > 0 {
                    continue;
                }
                shown += 1;
                let op = history[done as usize];
                text.push_str(&format!("; {name}: {done} of {} calls completed, stopped at a call of kind {op}", p.BreadcrumbCount));
                // (a list of copies of the capture's contents: which copy)
                // (the system counts other calls too, the list's start among them: by the copies)
                let copy = |op: &i32| {
                    [D3D12_AUTO_BREADCRUMB_OP_COPYBUFFERREGION.0, D3D12_AUTO_BREADCRUMB_OP_COPYTEXTUREREGION.0].contains(op)
                };
                let copies = history.iter().filter(|op| copy(op)).count();
                let before = history[..done as usize].iter().filter(|op| copy(op)).count();
                if built.is_none()
                    && let Some(calls) = self.own_calls.borrow().iter().find(|c| c.len() == copies)
                    && let Some(call) = calls.get(before)
                {
                    text.push_str(&format!(": copy {before} of {copies}, {call}"));
                }
                let (completed, at_run) = stopped_run(&history, done as usize);
                if let Some(b) = built {
                    let run = |k: usize| {
                        b.runs.get(k).map(|&(command, pso)| format!("command {command} ({})", self.pipeline_name(pso)))
                    };
                    match (at_run, run(completed), completed.checked_sub(1).and_then(run)) {
                        (true, Some(here), _) => text.push_str(&format!(": {here}")),
                        (_, next, Some(before)) => {
                            text.push_str(&format!(", after {before}"));
                            if let Some(next) = next {
                                text.push_str(&format!(" and before {next}"));
                            }
                        }
                        (_, Some(next), None) => text.push_str(&format!(", before {next}")),
                        _ => {}
                    }
                }
                if shown == 6 {
                    break;
                }
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_run_a_list_stopped_at_is_counted_among_the_runs_alone() {
        let (barrier, dispatch, copy, indirect) = (
            D3D12_AUTO_BREADCRUMB_OP_RESOURCEBARRIER.0,
            D3D12_AUTO_BREADCRUMB_OP_DISPATCH.0,
            D3D12_AUTO_BREADCRUMB_OP_COPYBUFFERREGION.0,
            D3D12_AUTO_BREADCRUMB_OP_EXECUTEINDIRECT.0,
        );
        let history = [barrier, dispatch, dispatch, copy, indirect];
        // nothing completed: before the first run
        assert_eq!(stopped_run(&history, 0), (0, false));
        // the barrier completed: the first dispatch is what did not
        assert_eq!(stopped_run(&history, 1), (0, true));
        assert_eq!(stopped_run(&history, 2), (1, true));
        // both dispatches completed, stopped at the copy
        assert_eq!(stopped_run(&history, 3), (2, false));
        assert_eq!(stopped_run(&history, 4), (2, true));
        // past the end: all three ran
        assert_eq!(stopped_run(&history, 9), (3, false));
    }

    #[test]
    fn reasons_have_names() {
        assert!(reason_name(0x887A_0006).starts_with("hung"));
        assert!(reason_name(0x887A_0005).starts_with("removed"));
        assert!(reason_name(1).contains("no name"));
    }
}
