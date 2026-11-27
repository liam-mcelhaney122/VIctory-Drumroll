// The title's compute program 53bf43a0abccda0e by hand: each texel of the target is the
// largest of the four source texels around it (one gather), inside the size a constant buffer
// gives.
// target: cs_6_6
cbuffer UserData : register(b0) { uint4 ud0; uint4 ud1; };
SamplerState point_clamp : register(s0);
struct Size { uint2 size; };

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    ConstantBuffer<Size> c = ResourceDescriptorHeap[(ud1.y + 64) >> 5];
    if (id.x >= c.size.x || id.y >= c.size.y) return;
    Texture2D<float4> source = ResourceDescriptorHeap[ud1.y >> 5];
    RWTexture2D<float4> target = ResourceDescriptorHeap[(ud1.y + 32) >> 5];
    float4 four = source.GatherRed(point_clamp, (float2(id.xy) + 0.5) / float2(c.size));
    float largest = max(max(four.x, four.y), max(four.z, four.w));
    target[id.xy] = float4(largest, largest, largest, largest);
}
