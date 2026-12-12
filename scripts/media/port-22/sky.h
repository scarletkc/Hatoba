#pragma once
#include "atmosphere.h"
V coast[8192];
void terrain() {
    for (int i = 0; i < 8192; i++) {
        float x = (i / 8190.f - .5f) * 3.4f;
        auto ridge = [&](float s, float freq) {
            return fractal({x * freq, s, .38f}, 9) + .16f * fractal({x * freq * 11, s + 20, 0}, 6) - .09f;
        };
        coast[i] = V(.177f * ridge(46, 6) + .014f, .133f * ridge(92, 7), .091f * ridge(22, 12) - .013f) *
                   (.42f + .86f * ss(.13f, .5f, abs(x)) + .64f * glow(x * 9)) *
                   (1 - .98f * glow((x - .28f) * 11));
    }
}
V Weather::sky(V d, float time) const {
    float y = max(.0001f, d.y);
    float a = atan2f(d.x, d.z);
    float v = y / sqrtf(max(1.e-6f, 1 - y * y));
    Cloud c = clouds(a + time * .0035f, v);
    float dist = sqrtf(sq(a - sun) + sq(v - .053f));
    float light = glow(dist * 3.8f);
    float ground = expf(-v * 12);
    V day = V(.07f, .197f, .32f) * glow(v * 1.7f) + V(.42f, .46f, .52f) * ground;
    day += V(1, .24f, .048f) * light * (.28f + 2.68f * ground);
    day += V(1, .54f, .19f) * (ss(.019f, .015f, dist) * 22 + glow(dist * 28) * 4.6f);
    V cover = V(.026f, .058f, .113f) * (.53f + .5f * ground);
    cover += c.light * (V(.095f, .225f, .36f) + V(.98f, .54f, .29f) * light * 1.64f);
    V color =
        day * c.trans + cover * (1 - c.trans) + V(.37f, .14f, .055f) * light * (c.light + ground * .52f);
    color = mix(color, day, expf(-y * 23));
    V dark =
        V(.002f, .008f, .026f) + V(.025f, .12f, .26f) * (c.trans * .39f + c.light * .27f + ground * .66f);
    color = mix(.275f * color, dark, night);
    if (v < .28f) {
        float index = sat(a / 3.4f + .5f) * 8190;
        int i = int(index);
        auto mountains = mix(coast[i], coast[i + 1], fract(index));
        float haze = ss(.14f, .0f, v);
        V mist = mix(V(.024f, .053f, .094f) + light * V(.38f, .12f, .032f), V(.007f, .027f, .075f), night);
        color = mix(color, mist * (.48f + .81f * haze), ss(-.001f, .001f, mountains.x - v));
        color = mix(color, mist * (.21f + .38f * haze), ss(-.001f, .001f, mountains.y - v));
        color = mix(color, mist * (.046f + .17f * haze), ss(-.001f, .001f, mountains.z - v));
    }
    if (v < .06f) {
        float quays = ss(.46f, .71f, noise(V(a * 36, 22, 0)));
        float lamps = rnd(uint32_t(int((a + 4) * 650)));
        float loc = .005f + .0016f * noise(V(a * 90, 1, 2)) + .008f * sq(lamps);
        color += V(1, .394f, .081f) * ss(.90f, .99f, lamps) * quays * glow((v - loc) * 1550);
        float mist = glow(v * 60) * (.29f + noise({a * 12 + time * .055f, v * 150, 3}));
        color += mix(V(.024f, .037f, .05f), V(.015f, .039f, .076f), night) * mist;
    }
    return color;
}
