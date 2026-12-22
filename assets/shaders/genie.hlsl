// The genie: every pixel looks up which part of the window has slid there.
// Compiled to genie_vs.cso and genie_ps.cso with shaders/build.py
cbuffer C : register(b0) {
    float4 from;   // window, turned as if the Dock were at the bottom: left, top, width, height
    float4 to;     // icon, turned the same way
    float far, slide, bend, fade;
    float2 org;    // place of the overlay on the desktop
    float side;    // 0 bottom, 1 right, 2 left
    float pad;
};
Texture2D pic : register(t0);
SamplerState smp : register(s0);

float4 vs(uint i : SV_VertexID) : SV_Position {
    return float4(i == 2 ? 3 : -1, i == 1 ? -3 : 1, 0, 1);
}

float4 ps(float4 sv : SV_Position) : SV_Target {
    float2 p = sv.xy + org;
    float2 q = side < 0.5 ? p : side < 1.5 ? p.yx : float2(p.y, -p.x);
    float v = (q.y - from.y - slide) / from.w;
    if (v < 0 || v > 1 || q.y > far) discard;
    float s = smoothstep(0, 1, (q.y - from.y) / (far - from.y)) * bend;
    float a = lerp(from.x, to.x, s);
    float b = max(lerp(from.x + from.z, to.x + to.z, s), a + 1);
    float u = (q.x - a) / (b - a);
    float cover = saturate(q.x - a + 0.5) * saturate(b - q.x + 0.5);
    if (cover <= 0) discard;
    float2 uv = side < 0.5 ? float2(u, v) : side < 1.5 ? float2(v, u) : float2(1 - v, u);
    float du = 1 / (b - a), dv = 1 / from.w;
    float2 gx = side < 0.5 ? float2(du, 0) : float2(dv, 0);
    float2 gy = side < 0.5 ? float2(0, dv) : float2(0, du);
    return pic.SampleGrad(smp, uv, gx, gy) * cover * fade;
}
