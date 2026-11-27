// The title's compute program 4763147331717b20, written by hand from what its translation
// does: alpha raised to a power, in place (docs/card-time-nvidia.md, "Translated against
// hand-written"). Bound as the translation is: the stage's eight user-data dwords are root
// constants at b0, views are taken from the heap by the slot a dword names (address / 32).
// target: cs_6_6
cbuffer UserData : register(b0) { uint4 ud0; uint4 ud1; };

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    RWTexture2D<float4> image = ResourceDescriptorHeap[ud1.x >> 5];
    float4 v = image[id.xy];
    image[id.xy] = float4(v.rgb, pow(v.a, asfloat(ud1.y)));
}
