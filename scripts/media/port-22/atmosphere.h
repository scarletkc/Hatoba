#pragma once
#include "sea.h"

// Optical depth and direct light, baked in angular space for a slowly drifting cloud deck.
constexpr int SW = 3072, SH = 1024;
struct Cloud {
    float trans, light;
};
std::vector<Cloud> deck(SW *SH);
float density(V p, int octaves) {
    float h = p.y;
    return ss(.32f, .56f, h) * ss(1.46f, 1.16f, h) *
           max(0.f, (fractal(p, octaves) - .502f - .17f * sq(h - .88f)) * 10);
}
extern "C" void sky_table(Cloud *data, bool generate) {
    if (generate) {
#pragma omp parallel for schedule(dynamic, 8)
        for (int y = 0; y < SH; y++) {
            for (int x = 0; x < SW; x++) {
                float a = (x / (SW - 1.f) - .5f) * 3.4f;
                float v = .004f + 1.52f * sq(y / (SH - 1.f));
                V ray = unit(V(sinf(a), v, cosf(a)));
                float trans = 1, light = 0;
                float step = min(.58f, .024f / ray.y);
                V p = V(1.2f, 0, 6.42f) + ray * (.32f / ray.y + rnd(y * SW + x) * step);
                for (int j = 0; j < 56 && trans > .008f; j++, p += step * ray) {
                    float cloud = density(p, 6);
                    if (cloud <= 0) {
                        continue;
                    }
                    float tau = 0;
                    for (float l : {.052f, .16f, .395f, .81f}) {
                        tau += density(p + V(.16f, .15f, .98f) * l, 4) * l;
                    }
                    float alpha = 1 - expf(-cloud * step * 9);
                    light += trans * alpha * (expf(-5.5f * tau) * .88f + expf(-1.33f * tau) * .12f);
                    trans *= 1 - alpha;
                }
                data[y * SW + x] = {trans, light};
            }
        }
    }
    std::copy(data, data + SW * SH, deck.begin());
}

inline Cloud clouds(float u, float v) {
    float x = sat(u / 3.4f + .5f) * (SW - 2), y = sqrtf(sat((v - .004f) / 1.52f)) * (SH - 2);
    int i = int(y) * SW + int(x);
    auto row = [&](int z) {
        return Cloud{mix(deck[z].trans, deck[z + 1].trans, fract(x)),
                     mix(deck[z].light, deck[z + 1].light, fract(x))};
    };
    Cloud a = row(i), b = row(i + SW);
    return {mix(a.trans, b.trans, fract(y)), mix(a.light, b.light, fract(y))};
}
