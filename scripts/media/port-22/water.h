#pragma once
#include "sea.h"
struct Swell {
    float height, dx, dz, crest;
    Swell operator+(Swell b) const { return {height + b.height, dx + b.dx, dz + b.dz, crest + b.crest}; }
    Swell operator-(Swell b) const { return {height - b.height, dx - b.dx, dz - b.dz, crest - b.crest}; }
    Swell operator*(float k) const { return {height * k, dx * k, dz * k, crest * k}; }
};
struct Ocean {
    const Swell *field;
    float time;
    Swell sample(float x, float z) const {
        float u = x * 8, v = z * 8;
        int i = int(floorf(u)) & 511, j = int(floorf(v)) & 511;
        auto row = [&](int v) { return mix(field[v * 512 + i], field[v * 512 + ((i + 1) & 511)], fract(u)); };
        return mix(row(j), row((j + 1) & 511), fract(v));
    }
    float trace(V o, V r) const {
        if (r.y >= -.0001f) {
            return 1e6f;
        }
        float t = -o.y / r.y;
        if (t > 130) {
            return t;
        }
        for (int i = 0; i < 5; i++) {
            V p = o + t * r;
            Swell f = sample(p.x, p.z);
            float err = (p.y - f.height);
            t += err / max(.17f, -r.y + r.x * f.dx + r.z * f.dz);
        }
        return max(t, .01f);
    }
    V normal(V p, float distance, float &crest) const {
        auto s = sample(p.x, p.z);
        auto k = sample(-p.z * 5.65f + time * 2.1f, p.x * 5.65f - time * 1.52f);
        auto g = sample((p.z + p.x) * 20 + time * 8, (p.z - p.x) * 20);
        float w = glow(distance * .013f), a = glow(distance * .058f);
        V n = V(-s.dx, 1, -s.dz);
        n += w * .56f * V(-k.dz, 0, k.dx) + a * .31f * V(-g.dx, 0, -g.dz);
        crest = s.crest + .12f * k.crest + .06f * g.crest;
        n.x *= .94f + .63f * ss(.13f, .4f, crest);
        return unit(n);
    }
};
