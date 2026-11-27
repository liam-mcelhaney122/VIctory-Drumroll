// The title's compute program 5741294cf872ffb9 by hand: one flag for each tile of 8x8 threads,
// set when any of the tile's source texels (four a thread, by two gathers) is marked in one
// texture and not zero in the other. The tile's threads share the flag through group-shared
// memory, as the title's program does.
// target: cs_6_6
cbuffer UserData : register(b0) { uint4 ud0; uint4 ud1; };
SamplerState point_clamp : register(s0);
struct Switches { uint4 pad[3]; uint on; };
groupshared uint any_lit;

[numthreads(8, 8, 1)]
void main(uint3 group : SV_GroupID, uint3 thread : SV_GroupThreadID, uint3 id : SV_DispatchThreadID) {
    ByteAddressBuffer view = ResourceDescriptorHeap[ud1.y >> 5];
    Texture2D<float4> values = ResourceDescriptorHeap[(ud1.x + 3040) >> 5];
    Texture2D<float4> marks = ResourceDescriptorHeap[(ud1.x + 3968) >> 5];
    ConstantBuffer<Switches> switches = ResourceDescriptorHeap[(ud1.x + 5696) >> 5];
    bool first = thread.x == 0 && thread.y == 0;
    if (first) any_lit = 0;
    float2 texel = asfloat(view.Load2(76));
    float2 at = (float2(id.xy) + 0.5) * (texel + texel);
    float4 v = values.GatherRed(point_clamp, at);
    float4 m = marks.GatherRed(point_clamp, at);
    bool4 lit = and(abs(m) > 0, v * v > 0);
    uint flag = switches.on != 0 && any(lit) ? 1 : 0;
    GroupMemoryBarrierWithGroupSync();
    InterlockedMax(any_lit, flag);
    GroupMemoryBarrierWithGroupSync();
    if (first) {
        RWTexture2D<float4> tiles = ResourceDescriptorHeap[(ud1.y + 32) >> 5];
        float f = float(any_lit);
        tiles[group.xy] = float4(f, f, f, f);
    }
}
