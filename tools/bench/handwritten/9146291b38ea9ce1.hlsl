// The title's compute program 9146291b38ea9ce1 by hand: the head of each record of a buffer
// set to (0, 1, 1, 0).
// target: cs_6_6
cbuffer UserData : register(b0) { uint4 ud0; uint4 ud1; };

[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    RWByteAddressBuffer records = ResourceDescriptorHeap[ud1.x >> 5];
    records.Store4(ud1.y * id.x, uint4(0, 1, 1, 0));
}
