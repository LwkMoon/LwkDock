// The body of the dock: a rounded slab of glass that lies on the picture
// behind it. Output is premultiplied.

cbuffer Glass : register(b0) {
    float2 view;    // size of the surface in pixels
    float scale;    // pixels per unit
    float radius;
    float4 slab;    // centre, half size
    float4 tint;    // colour, how much of it
    float4 rim;     // colour, brightness
    float4 halo;    // colour of the light around the slab, strength
    float4 cursor;  // x, y, strength, unused
    float opacity;
    float shadow;
    float bend;     // how far the rim shifts what is behind it
    float tail;     // where a tip points down from the slab, up if negative, or 0
};

Texture2D sharp : register(t0);
Texture2D soft : register(t1);
SamplerState linear_clamp : register(s0);

float4 cover(uint id : SV_VertexID) : SV_Position {
    // One triangle that is larger than the screen.
    return float4(id == 1 ? 3 : -1, id == 2 ? -3 : 1, 0, 1);
}

float distance_to(float2 p) {
    float2 q = abs(p) - slab.zw + radius;
    float d = length(max(q, 0)) + min(max(q.x, q.y), 0) - radius;
    if (tail != 0) {
        // A square on its corner, that flows into the edge.
        float2 t = abs(p - float2(abs(tail) - slab.x, sign(tail) * slab.w));
        float e = (t.x + t.y - 10 * scale) * 0.7071;
        float k = 7 * scale;
        float h = max(k - abs(d - e), 0) / k;
        d = min(d, e) - h * h * k / 4;
    }
    return d;
}

float3 behind(float2 px, float blur) {
    float2 uv = px / view;
    return lerp(sharp.SampleLevel(linear_clamp, uv, 0).rgb, soft.SampleLevel(linear_clamp, uv, 0).rgb, blur);
}

// Blurs in one direction, for the live picture. `slab.xy` is a step along it and
// `slab.zw` one across, so that no pixel is left out when it gets smaller.
float4 soften(float4 at : SV_Position) : SV_Target {
    float2 uv = at.xy / view;
    float3 sum = 0;
    float total = 0;
    for (int i = -16; i <= 16; i++) {
        float t = i * 0.5;
        float w = exp(-t * t / 24);
        float2 p = uv + t * slab.xy;
        sum += w * (sharp.SampleLevel(linear_clamp, p + slab.zw, 0).rgb + sharp.SampleLevel(linear_clamp, p - slab.zw, 0).rgb);
        total += 2 * w;
    }
    return float4(sum / total, 1);
}

float4 glass(float4 at : SV_Position) : SV_Target {
    float2 p = at.xy - slab.xy;
    float d = distance_to(p);

    // Outside: a shadow that falls down a little, and the halo. Both fade out
    // before the lower edge of the surface, so they never end in a hard line.
    float fade = smoothstep(0, 9 * scale, view.y - at.y);
    float below = max(distance_to(p - float2(0, 3 * scale)), 0) / scale;
    float dark = shadow * exp(-below * below / 90) * fade;
    float lit = halo.a * exp(-max(d, 0) / (7 * scale)) * fade;
    float4 outside = float4(halo.rgb * lit, saturate(dark + lit * 0.35));
    if (d > 1) return outside * opacity;

    // Which way is out, from the slope of the distance.
    float2 out_dir = float2(distance_to(p + float2(0.5, 0)) - distance_to(p - float2(0.5, 0)),
                            distance_to(p + float2(0, 0.5)) - distance_to(p - float2(0, 0.5)));
    out_dir /= max(length(out_dir), 1e-4);

    // The rim works like a lens: the closer to the edge, the stronger. Red and
    // blue bend by a slightly different amount.
    float edge = saturate(1 + d / (15 * scale));
    float lens = edge * edge * edge;
    float2 shift = out_dir * lens * bend * scale;
    float blur = 1 - 0.8 * lens;
    float3 c;
    c.r = behind(at.xy - shift * 0.92, blur).r;
    c.g = behind(at.xy - shift, blur).g;
    c.b = behind(at.xy - shift * 1.08, blur).b;
    c = lerp(c, tint.rgb, tint.a);

    // Sheen from above, the bright line of the rim, and light under the cursor.
    float height = saturate(0.5 - p.y / (2 * slab.w));
    c += rim.rgb * rim.a * 0.07 * height * height;
    float facing = dot(out_dir, float2(-0.45, -0.893));
    float direction = 0.34 + 0.66 * pow(saturate(facing), 1.5) + 0.28 * pow(saturate(-facing), 3);
    float thin = 1 - smoothstep(0.35 * scale, 1.35 * scale, abs(d + 0.8 * scale));
    c += rim.rgb * rim.a * direction * (thin + 0.16 * lens);
    float2 g = (at.xy - cursor.xy) / (80 * scale);
    c += rim.rgb * cursor.z * exp(-dot(g, g)) * (0.10 + 0.5 * thin);

    // Half a step of noise, against bands in dark gradients.
    c += (frac(sin(dot(at.xy, float2(12.9898, 78.233))) * 43758.5453) - 0.5) / 255;

    return lerp(outside, float4(saturate(c), 1), saturate(0.5 - d)) * opacity;
}
