cbuffer Settings : register(b0) {
    float4 rect;
    float4 tint;
    float4 more;
};

void main(uint i : SV_VertexID, out float4 at : SV_Position, out float2 uv : TEXCOORD0) {
    uv = float2(i & 1, i >> 1);
    float2 p = rect.xy + uv * rect.zw;
    at = float4(p.x * 2 - 1, 1 - p.y * 2, 0, 1);
    if (more.x > 0) uv.x = 1 - uv.x;
}
