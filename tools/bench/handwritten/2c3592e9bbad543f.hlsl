// The title's compute program 2c3592e9bbad543f by hand: a texture copied to another inside the
// size a buffer's record gives.
// target: cs_6_6
cbuffer UserData : register(b0) { uint4 ud0; uint4 ud1; };

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    ByteAddressBuffer sizes = ResourceDescriptorHeap[ud1.y >> 5];
    uint2 size = sizes.Load2(ud1.z << 5);
    if (id.x >= size.x || id.y >= size.y) return;
    Texture2D<float4> source = ResourceDescriptorHeap[(ud1.y + 32) >> 5];
    RWTexture2D<float4> target = ResourceDescriptorHeap[(ud1.y + 64) >> 5];
    target[id.xy] = source.Load(int3(id.xy, 0));
}
