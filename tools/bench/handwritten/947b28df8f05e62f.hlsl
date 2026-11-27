// The title's compute program 947b28df8f05e62f by hand: one mip level of a texture copied to a
// place in another.
// target: cs_6_6
cbuffer UserData : register(b0) { uint4 ud0; uint4 ud1; };
struct Copy { uint3 size; uint mip; uint2 at; };

[numthreads(8, 8, 1)]
void main(uint3 group : SV_GroupID, uint3 id : SV_DispatchThreadID) {
    ConstantBuffer<Copy> c = ResourceDescriptorHeap[(ud1.x + 64) >> 5];
    if (c.size.x - 1 < id.x || c.size.y - 1 < id.y || c.size.z - 1 < group.z) return;
    Texture2D<float4> source = ResourceDescriptorHeap[ud1.x >> 5];
    RWTexture2D<float4> target = ResourceDescriptorHeap[(ud1.x + 32) >> 5];
    target[id.xy + c.at] = source.Load(int3(id.xy, c.mip));
}
