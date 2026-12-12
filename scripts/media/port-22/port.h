#pragma once
#include "sea.h"

inline float cube(V o, V r, V lo, V hi, int &face) {
    V a = (lo - o) * V(1 / r.x, 1 / r.y, 1 / r.z);
    V b = (hi - o) * V(1 / r.x, 1 / r.y, 1 / r.z);
    V n = {min(a.x, b.x), min(a.y, b.y), min(a.z, b.z)};
    float near = max(max(n.x, n.y), n.z);
    float far = min(min(max(a.x, b.x), max(a.y, b.y)), max(a.z, b.z));
    face = near == n.x ? 0 : near == n.z ? 2 : 1;
    return near > 0 && near < far ? near : 1e6f;
}

Camera approach(float t) {
    if (t < 3.5f) {
        return Camera({-1 + .55f * t, 1.08f + .042f * t, 2 - 2.6f * t}, {0, 1.64f, 14}, 1.87f);
    }
    if (t < 5.25f) {
        float u = (t - 3.5f) / 1.75f;
        return Camera({12 - 8 * u, 5 + 6 * u, -5 - 6 * u}, {-1, 13 + 3 * u, 0}, 1.32f, .16f - .09f * u);
    }
    float u = ss(5.25f, 6.56f, t), fly = powf(ss(6.45f, 8.86f, t), 2.6f);
    return Camera({-6 + 6 * u, 2.3f + 2.5f * u - 2 * fly, -71 + 8 * u + 133 * fly}, {0, 12.8f - 21 * fly, 1},
                  1.54f);
}

struct Port {
    float t;
    Texture digit;
    float seam() const { return .018f + 6.7f * ss(5.91f, 7.9f, t); }
    V steel(V p, int face) const {
        float x = abs(p.x) - seam(), y = p.y;
        bool front = face == 2;
        float u = front ? x : p.z;
        float edge = min(x, 17 - x);
        float side = front ? edge : min(u, 18 - u);
        float tile = floorf(u * 2) + 125 * floorf(y);
        float slat = tri(u * 3.5f);
        float rough =
            .35f * rnd(int(tile) + 5192) + .41f * rnd(int(42 * u) + 4125) + .24f * rnd(int(151 * y));
        float seamLine = ss(.94f, 1, max(tri(u * 2), tri(y)));
        float plate = ss(.975f, 1, max(tri(u / 4), tri(y / 4)));
        V material = mix(V(.006f, .01f, .016f), V(.035f, .055f, .072f), rough);
        material *= .54f + .53f * slat - .45f * seamLine;
        material *= .65f + .35f * ss(0, 12, y);
        V amber = V(1, .128f, .013f);
        float heat = .5f + 1.8f * ss(5.47f, 6.84f, t);
        if (front) {
            float digitInk = digit.sample((p.x > 0 ? x : 17 - x) / 17, (21.4f - y) / 17);
            material += V(.41f, .48f, .53f) * digitInk * (.56f + .66f * rough);
            material *= 1 - .65f * plate;
            if (side < .65f) {
                material *= .31f;
            }
            material += V(.073f, .11f, .14f) * glow((side - .7f) * 110);
            material += amber * (.32f * glow(x * 1.57f) + .24f * glow((x - .71f) * 16)) * heat;
            if (x < .096f || abs(x - .64f) < .022f) {
                material += amber * (3 + heat);
            }
            if (side > .9f && side < 1.15f && tri(y / 1.8f) < .7f) {
                material *= .4f;
                if (tri(y / 1.8f) < .1f) {
                    material += amber * 2.1f;
                }
            }
            if (y > 22.32f || y < 3.3f) {
                float panel = tri(u * 2.2f);
                material *= .28f + panel * .64f;
                if (tri(y - .18f) > .83f && panel < .51f && rnd(int(tile) + 4) > .54f) {
                    material += ice * 1.22f;
                }
            }
            if (abs(y - 22.25f) < .043f || abs(y - 3.36f) < .046f) {
                material += ice * .25f;
            }
            if (y > 25.62f && tri(u * .33f) > .88f) {
                material += amber * 5;
            }
        } else {
            material *= .52f + .5f * slat;
            material += amber * .13f * glow((y - 12) * .1f);
            if (tri(u * .44f) > .95f && y > .73f && y < 25.28f) {
                material += amber * 2;
            }
            if (tri(y * .25f) > .97f) {
                material += ice * .48f;
            }
        }
        float scatter = glow(y * .34f);
        material += V(.074f, .108f, .141f) * scatter * .65f;
        return material;
    }
    float distance(V o, V r, int &face) const {
        float z = seam();
        int a, b;
        float left = cube(o, r, {-17 - z, -1, 0}, {-z, 26, 18}, a);
        float right = cube(o, r, {z, -1, 0}, {z + 17, 26, 18}, b);
        face = left < right ? a : b;
        return min(left, right);
    }
    V trace(V o, V d, float limit, V background) const {
        int f;
        float hit = distance(o, d, f);
        if (hit < limit) {
            V p = o + hit * d;
            return steel(p, f) + V(.006f, .012f, .022f) * ss(10, 90, hit);
        }
        if (o.z > 18 || d.z <= 0) {
            return background;
        }
        V p = o + d * (-o.z / d.z);
        float gap = seam();
        if (abs(p.x) > gap || p.y > 26) {
            return background;
        }
        float heat = ss(5.83f, 6.49f, t);
        V flare = fire * (.06f + heat * .42f) * glow((p.y - 9) / 6);
        return background + flare + V(.48f, .79f, 1) * ss(6.49f, 7.95f, t) * glow(p.y * .118f) * 2;
    }
};
