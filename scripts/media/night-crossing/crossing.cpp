#include "../port-22/sky.h"
#include "harbor.h"

Camera camera(float t, V boat) {
    if (t < 8) {
        float q = (t - 2.5f) / 5.5f;
        float angle = 2.14f - 1.38f * q;
        float distance = 4.3f + q * 1.84f;
        V eye = boat + V(distance * sinf(angle), .80f + 3.1f * sq(1 - q), -distance * cosf(angle));
        return Camera(eye, boat + V(0, .47f + .103f * q, .12f + q * .47f), 1.51f, .016f * sinf(t * .8f));
    }
    if (t < 13) {
        float q = (t - 8) / 5;
        float angle = -.79f + .77f * q, distance = 7 + q * 15;
        V eye = beacon + V(distance * sinf(angle), -.8f - 5 * q, -distance * cosf(angle));
        return Camera(eye, beacon + V(-distance * .19f, -.14f - 1.98f * q, 0), 1.64f);
    }
    float q = (t - 13) / 8;
    V eye = boat + V(5.5f - 1.38f * q, 1.43f + 1.09f * q, -9.65f - q * 6.7f);
    return Camera(eye, V(.43f, 3.5f + 1.52f * q, 32), 1.43f);
}

struct Crossing {
    float t;
    Ocean sea;
    Harbor port;
    Camera cam;
    V beam;
    Crossing(RTCDevice device, float time, Swell *waves)
        : t(time), sea{waves, t}, port(device, sea, t), cam(camera(t, port.boat)) {
        float a = (t - 10.32f) * 1.09f - .3f;
        beam = unit({sinf(a), -.082f, -cosf(a)});
    }

    V sky(V ray) const {
        float x = atan2f(ray.x, ray.z);
        float y = max(.0001f, ray.y);
        float v = y / sqrtf(max(.001f, 1 - y * y));
        V moon = unit({-.462f, .161f, 1});
        float r = len(ray - moon);
        float dusk = expf(-v * 10);
        float warmth = glow((x + .5f) * 1.9f);
        Cloud c = clouds(x + t * .004f, v);
        V air = V(.0028f, .009f, .032f) + V(.018f, .067f, .157f) * glow(v * 4.5f);
        air += mix(V(.065f, .11f, .2f), V(.48f, .133f, .052f), warmth) * dusk;
        V vapor = V(.012f, .028f, .066f) + c.light * (V(.045f, .088f, .18f) + V(.17f, .066f, .068f) * warmth);
        V col = mix(air, vapor, (1 - c.trans) * .72f);
        if (v > .07f) {
            float u = (x + 4) * 153, b = v * 153;
            unsigned id = int(u) + 7907u * int(b);
            float w = rnd(id);
            if (w > .958f) {
                float m = sq(fract(u) - .5f) + sq(fract(b) - .5f);
                col += V(.72f, .86f, 1) * (.5f + .5f * c.trans) * ss(.07f, .24f, v) * ss(.957f, 1, w) *
                       glow(m * 144);
            }
        }
        col += V(.47f, .59f, .72f) * glow(18 * r) * (.53f + .47f * c.trans);
        if (r < .043f) {
            col += V(1, .83f, .59f) * ss(.042f, .041f, r) * (.94f + 1.1f * fractal(ray * 60, 5));
        }
        if (v < .22f) {
            int i = int(sat(x / 3.4f + .5f) * 8190);
            V land = coast[i];
            V haze = mix(V(.034f, .061f, .105f), V(.123f, .052f, .062f), warmth);
            col = mix(col, haze, ss(-.001f, .001f, land.x * .72f - v));
            col = mix(col, haze * .43f, ss(-.001f, .001f, land.y * .83f - v));
            col = mix(col, V(.008f, .019f, .047f), ss(-.001f, .001f, land.z - v));
            col += V(.012f, .027f, .043f) * glow(67 * v);
        }
        return col;
    }
    V light(V o, V d) const {
        V to = beacon - o;
        float dist = len(to);
        V axis = to / dist;
        float facing = dot(axis, beam);
        float flare = glow(11 * sqrtf(max(.0f, 2 + 2 * facing)));
        float delta = len(axis - d) * dist;
        float alignment = dot(beam, d);
        float along = (alignment * dot(d, to) - dot(beam, to)) / max(.0001f, 1 - alignment * alignment);
        float z = dot(d, to) + along * alignment;
        float width = .48f + .085f * along;
        V separation = to + beam * along - d * z;
        float cone = ss(.1f, 1.5f, along) * ss(0, 2, z) * glow(along * .045f) * ss(0, 1, width);
        float radius = dot(separation, separation) / max(.001f, width * width);
        return amber *
               ((.21f + flare * 2.8f) * glow(delta * 1.38f) + .025f * glow(delta * .29f) +
                cone * (.064f * glow(radius * 1.9f) + .133f * ss(1.15f, .15f, radius)) * (1 + 4 * flare));
    }
    V color(V d, float &blur) const {
        V o = cam.eye;
        float limit = d.y < 0 ? sea.trace(o, d) : 1e6f;
        V col;
        if (!port.hit(o, d, limit, col)) {
            if (d.y >= 0)
                col = sky(d);
            else {
                V p = o + d * limit;
                float crest;
                V n = sea.normal(p, limit, crest);
                V local = p - port.boat;
                float trail = abs(local.x) - .36f + .27f * local.z + .065f * sinf(local.z * 4 + t * 3);
                float wake = glow(trail * 6) * ss(.94f, -.7f, local.z) * ss(-8, 0, local.z);
                n = unit(n + V(.04f * wake * sinf(trail * 26), 0, .024f * wake));
                V bounce = reflect(d, n);
                bounce.y = abs(bounce.y);
                V refl;
                float far = 130;
                if (!port.hit(p, bounce, far, refl))
                    refl = sky(bounce);
                float edge = 1 - sat(abs(dot(d, n)));
                float fres = .085f + .89f * sq(sq(edge)) * edge;
                V water = mix(V(.001f, .008f, .018f), V(.009f, .043f, .064f), ss(-.18f, .34f, crest));
                col = mix(water, refl, fres);
                col += V(.022f, .165f, .24f) * wake * ss(-.12f, .21f, crest) * (.46f + .54f * noise(p * 7));
                col += amber * .092f * glow(local.x * 1.65f) * glow(local.z * .92f);
                col = mix(col, V(.026f, .049f, .079f), ss(38, 170, limit) * .87f);
            }
        }
        if (t >= 8)
            col += light(o, d);
        float focus = t < 8 ? len(port.boat - o) : len(beacon - o);
        blur = t < 13 ? ss(.12f, .96f, abs(1 - focus / limit)) * (t < 8 ? .92f : 1.f) : 0;
        return col;
    }
};

extern "C" void render(float t, int w, int h, Swell *waves, V *pixels, float *blur) {
    static RTCDevice device = rtcNewDevice("threads=2");
    static const bool ready = (terrain(), true);
    Crossing scene(device, t, waves);
#pragma omp parallel for schedule(dynamic, 6)
    for (int j = 0; j < h; j++) {
        for (int i = 0; i < w; i++) {
            float x = (2 * i + 1.f - w) / w, y = (h - 2 * j - 1.f) / w;
            V d = scene.cam.ray(x, y);
            float &coc = blur[j * w + i];
            V col = scene.color(d, coc);
            if ((d.y < 0 && d.y > -.18f) || (t >= 8 && x > 0 && x < .58f)) {
                float temp;
                col = (col + scene.color(scene.cam.ray(x + .86f / w, y + .92f / w), temp)) * .5f;
            }
            pixels[j * w + i] = col * (1 - .38f * x * x - 1.24f * y * y);
        }
    }

    // Backlit droplets drift behind the folds, with their size set by projection.
    if (t < 8 || t >= 13) {
        for (int k = 0; k < 145; k++) {
            float age = fract(rnd(k) + t * .33f);
            V pos = scene.port.boat + V(.43f * sinf(k * 8.f + t) + age * .64f * cosf(k * 44.f),
                                        .18f + age * (1.5f * rnd(51 + k) + .23f),
                                        -1.36f - age * (1.37f + 2.9f * rnd(k + 171)));
            V q = scene.cam.project(pos);
            if (q.z < 1)
                continue;
            float u = (q.x + 1) * w * .5f, v = (h - q.y * w) * .5f;
            float r = w * (.0018f + .006f * rnd(221 + k)) / q.z;
            float power = sq(sinf(age * PI)) * (.18f + 2 * sq(sinf(k + t * 2.12f)));
            int span = int(5 * r) + 1;
            for (int j = max(0, int(v) - span); j < min(h, int(v) + span + 1); j++) {
                for (int i = max(0, int(u) - span); i < min(w, int(u) + span + 1); i++) {
                    float rr = (sq(i - u) + sq(j - v)) / sq(r);
                    pixels[j * w + i] += amber * (power * glow(rr));
                }
            }
        }
    }
}
