cbuffer Settings : register(b0) {
    float4 rect;  // left, top, width, height in 0..1
    float4 tint;  // contrast, brightness, saturation, hue
    float4 more;  // mirrored
};
Texture2D Picture : register(t0);
SamplerState Smooth : register(s0);

float3 adjust(float3 c) {
    c = (c - .5) * tint.x + .5;
    float high = max(c.r, max(c.g, c.b)), low = min(c.r, min(c.g, c.b)), range = high - low;
    if (range > 1e-5) {
        float hue = high == c.r ? (c.g - c.b) / range : high == c.g ? (c.b - c.r) / range + 2 : (c.r - c.g) / range + 4;
        float3 wheel = saturate(abs(frac(hue / 6 + tint.w + float3(1, 2. / 3, 1. / 3)) * 6 - 3) - 1);
        c = high - range * tint.z * (1 - wheel);
    }
    return c * tint.y;
}

float4 main(float4 at : SV_Position, float2 uv : TEXCOORD0) : SV_Target {
    float3 c = Picture.Sample(Smooth, uv).rgb;
    return float4(saturate(adjust(c)), 1);
}
