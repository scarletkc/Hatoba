#include "sky.h"
#include "water.h"
#include "port.h"
#include "corridor.h"
#include "blue.h"
#include "pier.h"

struct Scene {
    float time;
    Ocean ocean;
    Texture command;
    Port port;
    Weather sky;
    Camera cam;
    Scene(float t, Swell *waves, float *glyphs)
        : time(t), ocean{waves, t}, command{glyphs, 2400, 384}, port{t, {glyphs + 2400 * 384, 1024, 1024}},
          sky{.28f, t >= 11.5f  ? 1.f
                    : t >= 3.5f ? .68f
                                : 0.f},
          cam(t >= 21.5f   ? home(t)
              : t >= 11.5f ? Whale{t}.camera()
                           : approach(t)) {}
    V trace(V o, V r) const {
        V env = sky.sky(r, time);
        if (time >= 21.5f) {
            float a = atan2f(r.x, r.z);
            V orbit = r;
            spin(orbit.x, orbit.z, .79f);
            V skyLight =
                nocturne(orbit, env) * .35f + ice * (.055f * glow((r.y - .02f) * 6) + .065f * glow(6 * a));
            return Pier{time}.trace(o, r, 1e6f, skyLight);
        }
        if (time >= 11.5f) {
            return nocturne(r, env);
        }
        if (time >= 3.5f) {
            return port.trace(o, r, 1e6f, env);
        }
        if (r.z < .05f || o.z >= 14) {
            return env;
        }
        V p = o + ((14 - o.z) / r.z) * r;
        float x = p.x, y = p.y - 2.23f;
        int typed = int(9.999f * ss(.62f, 2.38f, time));
        float center = .80f * typed, shift = .35f + 3.56f * ss(.62f, 2.45f, time);
        float glyph = command.sample((x + shift) / 8.f, (.64f - y) / 1.28f);
        if (x + shift < center && glyph > .01f) {
            return V(2.0f, 2.9f, 3.9f) * glyph;
        }
        float dx = x + shift - center - .35f;
        float blink = 1 - .9f * gaussian((time - .59f) * 22) - .93f * gaussian((time - 2.97f) * 28);
        float d = max(abs(dx) - .24f, abs(y) - .63f);
        V emission = V(1, .122f, .013f) * blink;
        if (d < 0) {
            return emission * 4.8f;
        }
        return env + emission * (.18f * glow(d * 3) + .033f * glow(d * .76f));
    }
    V color(V r) const {
        V o = cam.eye;
        if (time >= 11.5f && time < 14) {
            return V(.001f, .007f, .024f) + ice * .025f * glow((r.y - .16f) * 3);
        }
        if (r.y >= 0) {
            return trace(o, r);
        }
        float t = ocean.trace(o, r);
        if (time < 11.5f && time >= 3.5f) {
            int f;
            float hit = port.distance(o, r, f);
            if (hit < t) {
                return port.steel(o + hit * r, f);
            }
        }
        if (time >= 21.5f && o.z + t * r.z > 0) {
            V building = Pier{time}.trace(o, r, t, V(-1));
            if (building.x >= 0) {
                return building;
            }
        }
        V p = o + t * r;
        float crest;
        V n = ocean.normal(p, t, crest);
        V bounce = reflect(r, n);
        bounce.y = abs(bounce.y);
        float edge = 1 - sat(abs(dot(r, n)));
        float fres = .065f + .91f * sq(sq(edge)) * edge;
        V refl = trace(p, bounce);
        V water = mix(V(.003f, .015f, .026f), V(.016f, .092f, .119f), ss(-.2f, .44f, crest));
        V col = mix(water, refl, fres);
        col += V(.14f, .21f, .25f) * ss(.36f, .6f, crest);
        if (t > 22) {
            V fog = sky.sky({r.x, .001f, r.z}, time);
            col = mix(col, fog, ss(22, 160, t) * .96f);
        }
        return col;
    }
};
extern "C" void frame(float t, int w, int h, Swell *waves, float *glyphs, V *dst, bool poster) {
    [[maybe_unused]] static const bool coastReady = (terrain(), true);
    Scene sc(t, waves, glyphs);
    if (poster) {
        sc.cam = Camera({3.6f, 2.15f, -31}, {-8.76f, 4.83f, 0}, 1.36f);
    }
#pragma omp parallel for schedule(dynamic, 4)
    for (int j = 0; j < h; j++) {
        for (int i = 0; i < w; i++) {
            V d = sc.cam.ray((2 * i + 1.f - w) / w, (h - 2 * j - 1.f) / w);
            float x = (2 * i + 1.f - w) / w, y = (h - 2 * j - 1.f) / w;
            if (t >= 8 && t < 11.5f) {
                V total;
                int samples = w >= 1500 ? 4 : 2;
                for (int k = 0; k < samples; k++) {
                    float dt = ((k + .5f) / samples - .5f) * .017f;
                    total += Arcade(t + dt).color(x + (.5f - k % 2) * .9f / w, y + (.5f - k / 2) * .9f / w);
                }
                dst[j * w + i] = total * (1 - .34f * x * x - .89f * y * y) / samples;
                continue;
            }
            V col = sc.color(d);
            if (d.y < 0 && d.y > -.145f && w >= 1500) {
                V b = sc.color(sc.cam.ray(x + .86f / w, y + .92f / w));
                col = (col + b) * .5f;
            }
            if (t >= 3.5f && t < 8) {
                float rush = ss(7.51f, 8, t);
                col += V(.71f, .98f, 1.4f) * sq(rush) * glow(x * 3) * (.4f + glow((y - .035f) * 10));
            }
            dst[j * w + i] = col * (1 - .31f * x * x - .95f * y * y);
        }
    }
    if (t >= 11.5f && t < 21.5f) {
        swim(t, w, h, sc.cam, dst, glyphs + 2400 * 384 + 1024 * 1024, sc.ocean);
    }
}
