#pragma once
#include "sea.h"

inline Camera home(float t) {
    float angle = .95f * (1 - ss(21.1f, 24.36f, t));
    float r = 16.53f - 11.34f * sq(1 - ss(21.24f, 25.26f, t));
    return Camera({-sinf(angle) * r, 1.044f, -cosf(angle) * r}, {0, 1.68f, 0}, 1.64f);
}

struct Pier {
    float t;
    float shape(V p) const {
        // Match the SVG's 104-unit posts and 88-unit brace at 100 units per metre.
        float stem = abs(p.x) - 1.72f;
        float cap = max(0.f, p.y - 3.56f);
        float edge = sqrtf(sq(stem) + cap * cap) - .52f;
        float brace = max(abs(p.x) - 1.72f, abs(p.y - 1.36f) - .44f);
        float x = min(edge, brace) + .075f, z = abs(p.z - .36f) - .285f;
        return min(max(x, z), 0.f) + sqrtf(sq(max(x, 0.f)) + sq(max(z, 0.f))) - .075f;
    }
    V trace(V o, V r, float limit, V bg) const {
        if (r.z <= 0 || o.z > .72f) {
            return bg;
        }
        float hit = max(0.f, -o.z / r.z);
        if (hit >= limit) {
            return bg;
        }
        V p = o + hit * r;
        float sdf = shape(p);
        float aura = .04f * glow(sdf * 4.1f);
        for (int i = 0; i < 18 && sdf > .001f; i++) {
            hit += sdf;
            p = o + hit * r;
            if (p.z > .72f || hit > limit) {
                return bg + ice * aura;
            }
            sdf = shape(p);
        }
        if (sdf > .001f) {
            return bg + ice * aura;
        }
        V n = unit({shape(p + V(.001f, 0, 0)) - sdf, shape(p + V(0, .001f, 0)) - sdf,
                    shape(p + V(0, 0, .001f)) - sdf});
        float rim = 1 - sat(-dot(n, r));
        V refl = reflect(r, n);
        float spec = glow((refl.x - .34f * refl.y - .51f) * 11);
        float sweep = p.x - .32f * p.y + 6.14f - 3.61f * (t - 21.5f);
        float band = glow(sweep * 1.42f);
        V steel = V(.018f, .034f, .075f) + V(.16f, .41f, .77f) * (spec + rim * rim + .09f) +
                  V(.16f, .19f, .23f) * (-n.z + .18f);
        steel *= .72f + .21f * tri(p.y * 7.1f) - .57f * ss(.967f, 1, tri(p.y * 1.68f));
        steel += ice * .095f * glow((tri(p.y * 1.68f) - .911f) * 81);
        V light = V(1.53f, 1.79f, 1.96f) * (.51f + .51f * ss(.43f, 3.7f, p.y));
        V base = mix(.47f * steel, light, ss(-.71f, .86f, -sweep) * sat(.09f - n.z));
        base += V(.77f, .87f, 1) * band * (.64f + .35f * spec);
        base += ice * (glow((p.y - .32f) * 7) + .09f * rim);
        return base;
    }
};
