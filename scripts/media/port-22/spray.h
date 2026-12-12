#pragma once
#include "whale.h"

struct Spray {
    const Skin &skin;
    V *pixels;
    int w, h;
    float t;
    void dotAt(float x, float y, float depth, float r, V color) const {
        if (x < -r || x > w + r || y < -r || y > h + r || depth <= .25f) {
            return;
        }
        int rad = 1 + int(r);
        for (int j = max(0, int(y) - rad); j <= min(h - 1, int(y) + rad); j++) {
            for (int i = max(0, int(x) - rad); i <= min(w - 1, int(x) + rad); i++) {
                if (depth > skin.field[j * w + i].depth + .06f) {
                    continue;
                }
                float val = 1 - (sq(i + .5f - x) + sq(j + .5f - y)) / (r * r);
                if (val > 0) {
                    pixels[j * w + i] += color * sq(val);
                }
            }
        }
    }
    void drop(V pos, V velocity, float r, V color) const {
        V q = skin.cam.project(pos);
        if (q.z <= .5f || abs(q.x) > 1.1f || abs(q.y) > .57f) {
            return;
        }
        V prev = skin.cam.project(pos - velocity * .012f);
        float x = (q.x + 1) * w * .5f, y = (h - q.y * w) * .5f;
        float dx = (prev.x - q.x) * w * .5f, dy = (q.y - prev.y) * w * .5f;
        int n = min(6, 1 + int(sqrtf(dx * dx + dy * dy)));
        r = max(.92f, r * w / 1920.f);
        for (int j = 0; j < n; j++) {
            float v = float(j) / n;
            dotAt(x + dx * v, y + dy * v, q.z, r, color * (1.f / n));
        }
    }
    void run() const {
        if (t < 14) {
            for (int i = 0; i < 2290; i++) {
                float z = rnd(i + 7), v = rnd(i + 12);
                float x = w * fract(rnd(i + 93) + .05f * (t - 12) * (1 + z));
                float y = h * fract(v - .122f * (t - 12) * (.45f + z));
                float r = w / 1920.f * (1.6f + sq(z * z) * 8);
                dotAt(x, y, .15f + z * 7, r, ice * (.02f + .49f * sq(rnd(i + 482))) / (1 + r * .29f));
            }
            return;
        }
        float now = skin.whale.flight();
        for (uint32_t i = 0; i < 92000; i++) {
            bool rising = i % 2 == 0;
            float u = rnd(8 * i + 17);
            float birth = (rising ? 13.47f : 17.54f) + 2.51f * u + .46f * rnd(i * 17 + 38);
            float age = now - birth;
            if (age < 0 || age > 1.77f) {
                continue;
            }
            float a = TAU * rnd(8 * i + 1);
            float x = rising ? -13.54f : 13.54f;
            float scatter = .36f + 1.16f * sinf(u * PI);
            float speed = 1.1f + 2.9f * rnd(8 * i + 6);
            V velocity =
                V(cosf(a) * speed + .84f, (1.2f + 7.46f * sq(rnd(8 * i + 9))) * (.73f + .26f * sinf(u * 16)),
                  sinf(a) * speed);
            V origin = V(x + scatter * cosf(a), .02f, scatter * sinf(a));
            V pos = origin + age * velocity - V(0, 4.905f * age * age, 0);
            if (pos.y < 0) {
                continue;
            }
            float size = .9f + 1.82f * sq(rnd(8 * i + 2));
            float intensity = (.24f + 2.69f * sq(rnd(8 * i + 4))) * ss(1.55f, .21f, age);
            drop(pos, velocity - V(0, 9.81f * age, 0), size, V(.34f, .77f, 1.16f) * intensity);
            if (i % 6 == 0) {
                drop(pos + V(.36f, 0, .11f), V(), size * 7, ice * .013f * intensity);
            }
        }
        // Water carried up by the animal inherits some forward momentum before falling away.
        for (uint32_t i = 0; i < 34000; i++) {
            float u = rnd(19 * i), v = rnd(19 * i + 1);
            float birth = 13.76f + 2.56f * u + 1.94f * rnd(19 * i + 2);
            float age = now - birth;
            if (age < 0 || age > 1.49f) {
                continue;
            }
            Whale source{birth};
            V origin = source.body(u, v);
            V velocity = V(3 * rnd(i * 19 + 3), rnd(i * 19 + 4) * 2.67f - 1.55f, -1.77f * rnd(i * 19 + 5));
            V p = origin + velocity * age - V(0, 4.905f * sq(age), 0);
            if (p.y <= 0) {
                continue;
            }
            V hue = i % 23 == 0 ? fire : V(.38f, .86f, 1.24f);
            drop(p, velocity - V(0, 9.81f * age, 0), .77f + 1.68f * sq(rnd(19 * i + 7)),
                 hue * (.28f + 2.12f * sq(rnd(19 * i + 8))) * ss(1.48f, .29f, age));
        }
    }
};
