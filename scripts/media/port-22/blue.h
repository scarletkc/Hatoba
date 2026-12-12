#pragma once
#include "spray.h"
inline V nocturne(V ray, V color) {
    float a = atan2f(ray.x, ray.z);
    float h = ray.y;
    float x = (a + .135f) / .151f, y = (h - .163f) / .151f;
    float R = x * x + y * y;
    color =
        V(.001f, .004f, .017f) + .38f * color + ice * (.082f * glow(1.17f * R) + .13f * glow((R - 1) * 9));
    if (R < 1) {
        float z = sqrtf(1 - R);
        V p = V(x, y, z) * 3.44f;
        float ocean = fractal(p, 7);
        float pit = fractal(p * 5, 4);
        float luminance = .24f + 1.11f * ss(.31f, .79f, ocean) + pit * .35f;
        color =
            mix(color, V(.46f, .83f, 1.02f) * luminance * max(.03f, .78f + .31f * y - .38f * x + .18f * z),
                ss(1, .981f, R));
    }
    if (R > 1) {
        float xx = a * 62, yy = h * 62;
        uint32_t star = int(floorf(xx)) * 143 + int(floorf(yy)) * 16333;
        float d = sq(fract(xx) - rnd(star + 14)) + sq(fract(yy) - rnd(star + 12));
        float k = rnd(star);
        color += V(.41f, .75f, 1) * sq(k * k * k) * .00074f / (d + .0014f) * ss(.034f, .27f, h);
    }
    return color;
}

void swim(float t, int w, int h, Camera cam, V *canvas, float *glyphs, const Ocean &sea) {
    Skin skin(w, h, cam, t, glyphs);
    skin.build();
#pragma omp parallel for
    for (int j = 0; j < h; j++) {
        for (int i = 0; i < w; i++) {
            int idx = j * w + i;
            Fragment f = skin.field[idx];
            if (f.part != -1) {
                canvas[idx] = skin.shade(f);
            }
        }
    }
    if (t >= 14) {
#pragma omp parallel for
        for (int j = 0; j < h; j++) {
            for (int i = 0; i < w; i++) {
                int idx = j * w + i;
                if (skin.field[idx].part != -1) {
                    continue;
                }
                V d = cam.ray((2 * i + 1.f - w) / w, (h - 2 * j - 1.f) / w);
                if (d.y >= -.002f) {
                    continue;
                }
                V p = cam.eye - d * (cam.eye.y / d.y);
                float px = abs(p.x) - 13.54f;
                float r = sqrtf(px * px + p.z * p.z);
                if (p.z > 100 || p.z < -60) {
                    continue;
                }
                auto ripple = sea.sample(p.x, p.z);
                float energy = ss(.09f, .54f, ripple.crest + .26f * noise(p * 4.13f + V(t * 1.8f)));
                float age = skin.whale.flight() - (p.x < 0 ? 13.5f : 17.62f);
                float broken = ss(0, .3f, age) * ss(4.11f, 2.13f, age);
                canvas[idx] += ice * (energy * 1.03f + .022f) * glow((r - 2 * age) * .85f) * broken;
                // The reflected ray starts at the sea surface and meets the whale's plane at z = 0.
                if (p.z >= 0) {
                    continue;
                }
                V q = cam.project(p + V(d.x, -d.y, d.z) * (-p.z / d.z));
                float wave = ripple.dz * .84f + (noise({i * .138f, j * .75f, t * 2.53f}) - .5f) * .43f;
                int x = int((q.x + 1 + ripple.dx * .46f) * w / 2);
                int y = int((h - w * (q.y + wave * .33f)) / 2);
                if (x >= 0 && x < w && y >= 0 && y < h && skin.field[y * w + x].part >= 0) {
                    canvas[idx] += V(.042f, .19f, .3f) * sq(.53f + wave);
                }
            }
        }
    }
    Spray{skin, canvas, w, h, t}.run();
    if (t < 11.85f) {
        float glare = ss(11.87f, 11.47f, t);
        for (int i = 0; i < w * h; i++) {
            canvas[i] += V(.69f, .91f, 1.13f) * sq(glare) * 2.35f;
        }
    }
}
