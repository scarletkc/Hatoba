#pragma once
#include "sea.h"

struct Arcade {
    float t, eye, twist;
    static constexpr float spacing = 2.4f;
    static constexpr int bays = 42;
    Arcade(float time)
        : t(time - 8), eye(t * (13.3f + 4.42f * t)),
          twist(.28f * ss(0, 1.42f, t) - 3.44f * ss(.85f, 3.63f, t)) {}

    V rack(float z, float y, float slot, float distance) const {
        float x = fract(z);
        float strip = tri(z);
        float panel = fract(y * 2.6f);
        float grid = tri(y * 2.6f);
        int row = int(floorf(y * 2.6f));
        uint32_t seed = int(slot) * 431 + row * 1049;
        float dim = rnd(seed);
        float tick = fract(2 * t + dim * 22);
        float lamp = sat((rnd(seed + 21) - .52f) * 2.35f) * ss(.23f, .42f, tick);
        V beam = mix(V(.12f, .64f, 1), V(1, .24f, .028f), ss(.61f, .79f, dim));
        V metal = V(.022f, .033f, .056f) * (.71f + .62f * dim);
        if (strip > .92f) {
            metal *= .28f + .98f * glow((strip - .955f) * 104);
        } else if (grid > .9f) {
            metal *= grid > .976f ? .08f : 1.86f;
        } else if (x < .17f || x > .83f) {
            float dial = (x < .17f ? x - .12f : .88f - x) * 25;
            metal *= .32f;
            float d = sq(dial) + sq((panel - .55f) * 5.5f);
            metal += beam * (.19f + 3.14f * lamp) / (1 + 24 * d * d);
            if (abs(dial) < .36f && grid < .092f) {
                metal += beam * (.25f + lamp * 2.5f);
            }
        } else {
            float vent = tri(x * 35);
            float band = tri(panel * 4);
            float fade = glow(distance * .092f);
            metal *= .47f + fade * (.56f * vent + .2f * band - .32f);
            metal += beam * glow((panel - .66f) * 59) * lamp * ss(.23f, .29f, x) * ss(.79f, .78f, x);
        }
        metal += ice * .044f * glow((y - 1) * .8f);
        return metal;
    }

    struct Ring {
        float c, s;
        Ring(float angle) : c(cosf(angle)), s(sinf(angle)) {}
        V local(V d) const { return {c * d.x - s * d.y, s * d.x + c * d.y, d.z}; }
    };
    V color(float u, float v) const {
        V ray = Ring(twist).local({u, v, .84f + .16f * cosf(t * 1.7f)});
        float end = bays * spacing - eye;
        float depth = end;
        V surface = V(.28f, .91f, 1.4f) * (.74f + 1.65f * glow((t - 3.5f) * 4));
        V haze;
        V slope = ray / ray.z;
        constexpr float gapBase = 4.53f, gapSwing = .19f, hazeReach = .52f;
        // Rotation preserves the XY length, which bounds either component in every bay.
        float radius = sqrtf(sq(slope.x) + sq(slope.y));
        int enter = int((eye + (gapBase - gapSwing - hazeReach) / max(.001f, radius)) / spacing) - 1;
        for (int i = max(0, enter); i < bays; i++) {
            float z = i * spacing;
            float phi = .046f * i + .51f * sinf(i * .216f + 1.25f * t) * ss(0, 20, i) + .21f * ss(2, 3, t);
            Ring basis(phi);
            V r = basis.local(slope);
            float major = max(abs(r.x), abs(r.y));
            float reach = max(.0001f, major);
            float near = z - eye, far = near + spacing;
            float gap = gapBase + gapSwing * cosf(.87f * i + t * 2);
            float atFront = near * major - gap;
            bool ceiling = abs(r.y) > abs(r.x);
            float side = ceiling ? r.x : r.y;
            float axis = ceiling ? r.y : r.x;
            float slot = i + (ceiling ? 97 : 0) + (axis < 0 ? 163 : 0);
            V led = mix(V(.08f, .46f, 1), V(1, .25f, .047f), .22f + .22f * sinf(.54f * i));
            if (i % 5 == 0) {
                led = fire;
            }
            if (near > 0 && atFront > -hazeReach) {
                float along = side * near;
                haze += led * .095f * glow(12 * atFront);
                if (atFront >= 0) {
                    float inset = atFront;
                    surface = V(.015f, .022f, .038f) * (.21f + tri(along * 3));
                    surface += ice * (.18f * glow((inset - .105f) * 57) + .095f * glow((inset - .19f) * 92));
                    surface += led * glow(inset * 34) * 1.05f;
                    if (inset < .044f) {
                        surface += led * 1.35f;
                    }
                    if (inset > .25f && tri(along * 1.4f) > .92f) {
                        surface += ice * .23f;
                    }
                    depth = near;
                    break;
                }
            }
            if (far * major < gap) {
                continue;
            }
            float hit = gap / reach;
            float local = (hit - near) / spacing;
            float across = side * hit;
            float margin = gap - abs(across);
            depth = hit;
            surface = rack(local, across, slot, hit);
            if (local < .095f || local > .95f) {
                surface = V(.004f, .007f, .013f) + ice * .13f * glow((local - .069f) * 128);
                if (local < .034f) {
                    surface += led * 1.9f;
                }
            }
            if (margin < .62f) {
                float rail = glow((margin - .25f) * 18);
                surface = V(.01f, .018f, .04f) + ice * rail * .64f;
                if (abs(margin - .22f) < .064f) {
                    surface += V(.34f, .71f, 1.3f) * 2.21f;
                }
            }
            float signal = glow((hit - 14 - 5 * sinf(4 * t)) * .15f);
            surface += ice * signal * .076f;
            break;
        }
        float fog = ss(8, 104, depth);
        float endGlow = glow((end - depth) * .067f);
        float R = sqrtf(u * u + v * v);
        V atmosphere = mix(V(.012f, .058f, .14f), V(.28f, .64f, 1), fog);
        V color = .83f * surface * (1 - fog * .54f) + haze + .77f * atmosphere * (fog + .55f * endGlow) +
                  ice * .24f * glow(R * 9);
        color += V(.75f, .88f, 1) * ss(3.17f, 3.53f, t) * 2;
        return color + V(.56f, .74f, 1) * ss(.33f, 0, t) * glow(R * 3) * 2.4f;
    }
};
