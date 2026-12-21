// Pingfeng 亮度调暗(亮度缩放,生成调暗目标 targ)
// 只做亮度缩放,棋盘格与网点算法一律不在此处理

cbuffer DimParams : register(b0)
{
    float g_width;
    float g_height;
    float g_alpha;
    float g_pad0;
};

Texture2D<float4> g_src  : register(t0);
RWTexture2D<float4> g_out : register(u0);

[numthreads(8, 8, 1)]
void main(uint3 dtid : SV_DispatchThreadID)
{
    uint2 p = dtid.xy;
    if (p.x >= (uint)g_width || p.y >= (uint)g_height) return;

    float4 img = g_src[p];
    g_out[p] = float4(saturate(img.rgb * g_alpha), 1.0);
}
