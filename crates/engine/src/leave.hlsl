// The previous wallpaper's last picture leaves the screen. Where alpha is 0 the new wallpaper shows.
cbuffer Settings : register(b0) {
    float4 rect;
    float4 time;  // 0..1, kind, random number, width / height
    float4 more;
};
Texture2D Old : register(t0);
SamplerState Smooth : register(s0);

static const float PI = 3.14159265;

float hash(float2 p) {
    float3 q = frac(float3(p.xyx) * .1031 + time.z);
    q += dot(q, q.yzx + 33.33);
    return frac((q.x + q.y) * q.z);
}
float2 hash2(float2 p) { return float2(hash(p), hash(p + 71.7)); }
float noise(float2 p) {
    float2 i = floor(p), f = frac(p);
    f = f * f * (3 - 2 * f);
    return lerp(lerp(hash(i), hash(i + float2(1, 0)), f.x), lerp(hash(i + float2(0, 1)), hash(i + 1), f.x), f.y);
}
float clouds(float2 p) {
    float v = 0, a = .5;
    for (int i = 0; i < 5; i++) { v += noise(p) * a; p = p * 2.03 + 17.1; a *= .5; }
    return v / .97;
}
float2 turn(float2 p, float a) { float s, c; sincos(a, s, c); return float2(p.x * c - p.y * s, p.x * s + p.y * c); }
// The old picture, or nothing outside of it.
float4 old(float2 uv) {
    float inside = all(uv >= 0) && all(uv <= 1);
    return float4(Old.SampleLevel(Smooth, uv, 0).rgb, 1) * inside;
}
// Fades from 1 to 0 as `t` passes `at`, which lies in 0..1.
float gone(float at, float t, float soft) { return 1 - smoothstep(0, soft, t * (1 + soft) - at); }
// Nearest and second nearest point of a jittered grid: distance, distance, cell.
float4 cells(float2 p) {
    float2 base = floor(p); float4 best = float4(9, 9, 0, 0);
    for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++) {
        float2 c = base + float2(x, y);
        float d = length(c + .15 + .7 * hash2(c) - p);
        if (d < best.x) best = float4(d, best.x, c); else best.y = min(best.y, d);
    }
    return best;
}

float4 leave(float2 uv, float t, int kind) {
    float wide = time.w;
    float2 square = float2(uv.x * wide, uv.y), mid = float2((uv.x - .5) * wide, uv.y - .5);
    float reach = length(float2(wide, 1)) * .5;
    [forcecase] switch (kind) {
    case 1: { // mosaic
        float2 c = floor(square * 14);
        return old(uv) * gone(hash(c) * .8, t, .2);
    }
    case 2: // dissolve
        return old(uv) * step(t, hash(floor(uv * more.yz / 2)) * .998 + .001);
    case 3: return old(uv + float2(t, 0));
    case 4: return old(uv + float2(0, t));
    case 5: return old(uv) * gone(uv.x, t, .25);
    case 6: return old(uv) * gone(uv.y, t, .25);
    case 7: return old(uv) * gone(smoothstep(.2, .8, clouds(square * 3)), t, .25);
    case 8: { // burning paper
        float edge = smoothstep(.15, .85, clouds(square * 4)) * .75 + length(mid) / reach * .25;
        float left = edge * 1.02 - t * 1.15 + .06;
        float4 c = old(uv);
        c.rgb *= smoothstep(.0, .10, left);
        c.rgb += float3(1, .35, .05) * smoothstep(.035, .0, abs(left - .02)) * 1.4;
        return c * step(0, left);
    }
    case 9: return old(uv) * gone(length(mid) / reach, t, .06);
    case 10: { // zipper
        float open = saturate(t * 1.7 - uv.y * .7);
        float gap = open * open * .75, side = uv.x < .5 ? -1 : 1;
        float teeth = (frac(uv.y * 24) < .5) * .012 * side * (open > 0);
        float2 from = float2(uv.x - side * gap - teeth, uv.y);
        return old(from) * (side < 0 ? from.x < .5 : from.x >= .5);
    }
    case 11: { // double door
        float side = uv.x < .5 ? -1 : 1, x = uv.x < .5 ? uv.x * 2 : 2 - uv.x * 2;
        float shut = cos(t * PI / 2);
        float across = x / max(shut, .001);
        float y = (uv.y - .5) * (1 + across * sin(t * PI / 2) * .35) + .5;
        float2 from = float2(side < 0 ? across / 2 : 1 - across / 2, y);
        float4 c = old(from) * (across <= 1);
        c.rgb *= 1 - .6 * t;
        return c;
    }
    case 12: { // stripes
        float row = floor(uv.y * 16), way = fmod(row, 2) < 1 ? 1 : -1;
        return old(uv + float2(way * saturate(t * 1.5 - hash(row.xx) * .5), 0));
    }
    case 13: return old((uv - .5) / (1 + t * 2.5) + .5) * (1 - t);
    case 14: { // dripping
        float column = noise(float2(uv.x * 22, 0)) * .6 + noise(float2(uv.x * 90, 9)) * .15;
        float down = max(0, t * 1.8 - column) ;
        return old(uv - float2(0, down * down * 1.1 + down * .1));
    }
    case 15: { // bigger and bigger pixels
        float n = max(4, 400 * pow(1 - t, 3));
        float2 grid = float2(n, n / wide);
        return old((floor(uv * grid) + .5) / grid) * (1 - smoothstep(.55, 1, t));
    }
    case 16: { // bricks fall
        float row = floor(uv.y * 12), size = 8;
        float4 c = 0;
        // Look upwards for a brick that has fallen here.
        for (int k = 0; k < 13; k++) {
            float r = row - k;
            if (r < 0) break;
            float shift = fmod(r, 2) * .5, b = floor(uv.x * size + shift);
            float start = (1 - r / 12) * .55 + hash(float2(b, r)) * .15;
            float fall = max(0, t - start); fall = fall * fall * 7;
            float y = uv.y - fall;
            if (floor(y * 12) == r) { c = old(float2(uv.x, y)); break; }
        }
        return c;
    }
    case 17: { // brush strokes
        float2 p = turn(mid, -.5); float stroke = floor(p.y * 7 + 20);
        float along = p.x * (fmod(stroke, 2) < 1 ? 1 : -1) / (reach * 2) + .5;
        float bristles = noise(float2(p.x * 6, p.y * 160)) * .22;
        return old(uv) * gone(saturate((along * .75 + bristles) * .45 + hash(stroke.xx) * .5), t, .04);
    }
    case 18: { // twister
        float far = length(mid) / reach;
        float2 p = turn(mid, t * t * 9 * (1 - far));
        return old(float2(p.x / wide, p.y) + .5) * (1 - smoothstep(.35, 1, t));
    }
    case 19: { // black hole
        float far = length(mid) / reach, hole = t * t * 1.15;
        if (far < hole) return 0;
        float pull = (far - hole) / max(1.15 - hole, .001);
        float2 p = turn(normalize(mid) * pull * reach * 1.15, t * 5 * (1 - far));
        float4 c = old(float2(p.x / wide, p.y) + .5);
        return float4(c.rgb * smoothstep(0, .12, far - hole), c.a);
    }
    case 20: { // old television
        float tall = max(.004, 1 - smoothstep(0, .55, t)), narrow = 1 - smoothstep(.6, 1, t);
        float2 p = (uv - .5) / float2(max(narrow, .0001), tall) + .5;
        float4 c = old(p);
        c.rgb = lerp(c.rgb, 1, smoothstep(.2, .6, t)) * c.a;
        return c;
    }
    case 21: return old(uv) * gone(frac(atan2(mid.x, -mid.y) / (2 * PI) + 1), t, .02);
    case 22: { // breaking glass
        float2 p = square * 7;
        // Shards fall, so look above for one that ends up here.
        for (int k = 0; k < 10; k++) {
            float2 probe = float2(p.x, p.y - k * .75);
            float4 v = cells(probe);
            float start = length((v.zw / 7 - float2(wide * .5, .5))) / reach * .3 + hash(v.zw) * .12;
            float go = max(0, t - start);
            float2 moved = float2((hash(v.wz) - .5) * go * 1.5, go * go * 14);
            float2 from = p - moved;
            float4 w = cells(from);
            if (all(w.zw == v.zw)) {
                float4 c = old(float2(from.x / wide, from.y) / 7);
                c.rgb += smoothstep(.05, 0, w.y - w.x) * .35 * saturate(t * 12) * c.a;
                return c;
            }
        }
        return 0;
    }
    case 23: { // bullet holes
        float4 c = old(uv);
        for (int i = 0; i < 26; i++) {
            float2 at = hash2(float2(i, 3)); at.x *= wide;
            float since = t - i / 26. * .7, d = length(square - at);
            if (since > 0) {
                float r = .012 + since * since * 1.6 + noise(float2(atan2(square.y - at.y, square.x - at.x) * 5, i)) * .012;
                c.rgb *= lerp(.25, 1, smoothstep(r, r + .02, d));
                if (d < r) return 0;
            }
        }
        return c;
    }
    case 24: { // ice
        float4 v = cells(square * 9);
        float order = length(mid) / reach * .6 + hash(v.zw) * .35;
        float cold = saturate(t * 2.4 - (1 - order)), melt = gone(order, saturate(t * 2 - 1), .12);
        float rim = smoothstep(.12, 0, v.y - v.x);
        float2 bend = (hash2(v.zw) - .5) * .05 * cold;
        float4 c = old(clamp(uv + bend, 0, 1));
        c.rgb = lerp(c.rgb, c.rgb * float3(.6, .8, 1) + float3(.18, .26, .34) + rim * .5, cold);
        return c * melt;
    }
    case 25: { // boiling over
        float edge = 1 - uv.y;
        for (int i = 1; i <= 3; i++) {
            float2 p = float2(square.x * i * 5 + i * 3.7, uv.y * i * 5 + t * i * 5);
            float4 v = cells(p);
            edge = min(edge, 1 - uv.y + .25 - smoothstep(.45, 0, v.x) * .3);
        }
        return old(uv) * step(t * 1.3 - .05, edge);
    }
    case 26: { // through black
        float4 c = old(uv);
        c.rgb *= 1 - smoothstep(0, .5, t);
        return c * (1 - smoothstep(.5, 1, t));
    }
    }
    return old(uv) * (1 - smoothstep(0, 1, t));
}

float4 main(float4 at : SV_Position, float2 uv : TEXCOORD0) : SV_Target {
    return saturate(leave(uv, time.x, (int)time.y));
}
