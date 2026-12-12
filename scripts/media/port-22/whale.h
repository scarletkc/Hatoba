#pragma once
#include "sea.h"

// A station is a frame on the swimming axis. Fins use the same moving frame as their roots.
struct Station {
    V center, along, up, side;
    V point(float x, float y, float z) const { return center + along * x + up * y + side * z; }
};
struct Whale {
    float t;
    float flight() const { return t < 19.5f ? t : 19.25f + .8f * (t - 19.5f); }
    Station spine(float u) const {
        float f = flight();
        float travel = (f - 15.60f) * 8.17f - 20 * u;
        float theta = travel / 15.6f;
        float roll = .77f * cosf((f - 14) * 1.12f - u * 1.6f) - .17f;
        float yaw = .17f * sinf(u * 3.4f - f * .93f);
        float z = .84f * sinf(u * 3.37f + t * 1.42f);
        if (t < 14) {
            theta = -.11f;
            roll = -.072f;
            yaw = .0f;
        }
        V center = t < 14 ? V(10 - 20 * u, -.08f * 20 * u, z * .19f)
                          : V(15.6f * sinf(theta), 8.05f + 15.6f * (cosf(theta) - 1), z);
        V a = unit({cosf(theta), -sinf(theta), yaw});
        V vertical = unit(cross({0, 0, 1}, a));
        V side = cross(a, vertical);
        return {center, a, vertical * cosf(roll) + side * sinf(roll),
                side * cosf(roll) - vertical * sinf(roll)};
    }
    Camera camera() const {
        if (t < 14) {
            float v = ss(11.4f, 14.5f, t);
            V aim = spine(.216f).point(0, -.13f, -1.52f);
            return Camera(aim + V(1.24f + v * 2, .47f - v * .95f, -.82f - v * 7.55f), aim + V(.73f * v, 0, 0),
                          1.62f, .18f - .24f * v);
        }
        if (t < 19.5f) {
            float u = (t - 14) / 5.5f;
            float x = -11.5f + 20.8f * u;
            return Camera({x - 6 + 12 * u, 1.42f + 2.13f * u, -20.1f - 7 * sinf(u * PI)},
                          {x, 4.4f + .55f * sinf(u * PI), 0}, 1.54f, .035f * sinf(u * TAU));
        }
        float v = t - 19.5f;
        return Camera({24 + 1.2f * v, 2.21f, -9.1f - 2 * v}, {13 + 1.36f * v, 3.62f - 1.4f * v, 0}, 1.46f,
                      -.08f + .045f * v);
    }
    // Half-heights and half-breadths from rostrum to caudal peduncle.
    V profile(float u) const {
        static constexpr V sections[] = {{0, 0, 0},
                                         {.026f, .44f, .76f},
                                         {.12f, .98f, 1.29f},
                                         {.23f, 1.62f, 1.61f},
                                         {.31f, 1.865f, 1.74f},
                                         {.41f, 1.92f, 1.77f},
                                         {.51f, 1.69f, 1.57f},
                                         {.60f, 1.39f, 1.19f},
                                         {.68f, 1.08f, .81f},
                                         {.79f, .765f, .57f},
                                         {.91f, .43f, .28f},
                                         {1, .19f, .51f}};
        int j = 0;
        while (j < 10 && u > sections[j + 1].x) {
            j++;
        }
        V a = sections[j], b = sections[j + 1], prev = sections[max(j - 1, 0)],
          next = sections[min(j + 2, 11)];
        float interval = b.x - a.x, h = (u - a.x) / interval;
        return mix(a, b, h * h * (3 - 2 * h)) + (b - prev) * (h * sq(h - 1) * interval / (b.x - prev.x)) +
               (next - a) * (sq(h) * (h - 1) * interval / (next.x - a.x));
    }
    V body(float u, float v) const {
        V size = profile(u);
        float a = TAU * (v - .5f);
        float yy = sinf(a), zz = -cosf(a);
        float lip = .24f - .29f * ss(.045f, .211f, u);
        float folds = .013f * cosf(58 * a + 11 * u) * ss(0, -.52f, yy) * ss(.49f, .17f, u);
        float jaw = .028f * gaussian((yy - lip) * 26) * ss(.24f, .195f, u);
        float nose = .34f * ss(.26f, .005f, u);
        float dorsal = .68f * gaussian((u - .679f) * 55) * ss(.97f, .999f, yy);
        float bumps = .038f * ss(.19f, .05f, u) * sq(max(0.f, sinf(122 * u + 3 * a))) * sq(cosf(9 * a));
        return spine(u).point(-.32f * dorsal, nose + size.y * yy * (1 + folds - jaw + bumps) + dorsal,
                              size.z * zz * (1 + folds - jaw + bumps));
    }
    V fin(float u, float v, int sign) const {
        auto base = spine(.317f);
        float a = TAU * v;
        float chord = (.67f + .42f * ss(0, .35f, u)) * sqrtf(max(0.f, 1 - u)) * (1 + .084f * sinf(52 * u));
        float sweep = .15f * sinf(PI * u);
        float wave = .54f * sinf(t * 1.87f - u * 2 + sign);
        return base.point(-.01f - 4.7f * u + chord * cosf(a),
                          -.4f - u * (2.92f + wave) - .55f * sinf(u * PI) + .21f * chord * sinf(a),
                          sign * (1.2f + u * (3.4f + sweep) + .48f * chord * cosf(a)));
    }
    V fluke(float u, float v, int sign) const {
        auto base = spine(.973f);
        float a = TAU * v;
        float chord = (1.27f + .45f * ss(0, .16f, u)) * sqrtf(max(0.f, 1 - u)) * (1 + .026f * sinf(83 * u));
        float sweep = .33f * ss(.07f, .25f, u);
        float flex = .38f * sinf(t * 2.46f) - .36f * sq(u);
        return base.point(-.61f - sweep - 2.84f * sq(u) + chord * cosf(a),
                          -.9f * u + .14f * chord * sinf(a) + flex * (sweep + chord * cosf(a)),
                          sign * 4.01f * u);
    }
};

struct Surface {
    float x, y, z, u, v, light, edge, heightOverDepth;
    int part;
};
struct Fragment {
    float depth = 1e6f, u = 0, v = 0, light = 0, edge = 0;
    int part = -1;
};

struct Skin {
    int width, height;
    Camera cam;
    Whale whale;
    Texture type;
    std::vector<Fragment> field;

    Skin(int w, int h, Camera camera, float t, const float *glyphs)
        : width(w), height(h), cam(camera), whale{t}, type{glyphs, 1024, 64}, field(w * h) {}

    void triangle(Surface a, Surface b, Surface c) {
        if (a.z <= 0 || b.z <= 0 || c.z <= 0) {
            return;
        }
        if (max(a.heightOverDepth, max(b.heightOverDepth, c.heightOverDepth)) < 0) {
            return;
        }
        int x0 = max(0, int(min(a.x, min(b.x, c.x)))), x1 = min(width - 1, int(max(a.x, max(b.x, c.x))));
        int y0 = max(0, int(min(a.y, min(b.y, c.y)))), y1 = min(height - 1, int(max(a.y, max(b.y, c.y))));
        if (x1 < x0 || y1 < y0) {
            return;
        }
        float x = b.x - a.x, y = b.y - a.y, r = c.x - a.x, s = c.y - a.y;
        float area = x * s - y * r;
        if (abs(area) < 1e-6f) {
            return;
        }
        float inv = 1 / area;
        for (int j = y0; j <= y1; j++) {
            for (int i = x0; i <= x1; i++) {
                float dx = i + .5f - a.x, dy = j + .5f - a.y;
                float f = (dx * s - dy * r) * inv, g = (x * dy - y * dx) * inv, h = 1 - f - g;
                if (min(f, min(g, h)) < -.00001f) {
                    continue;
                }
                // Interpolated height/depth has the sign of world height for positive camera depths.
                if (h * a.heightOverDepth + f * b.heightOverDepth + g * c.heightOverDepth < 0) {
                    continue;
                }
                Fragment &out = field[j * width + i];
                float depth = h * a.z + f * b.z + g * c.z;
                if (depth >= out.depth) {
                    continue;
                }
                out = {depth,
                       h * a.u + f * b.u + g * c.u,
                       h * a.v + f * b.v + g * c.v,
                       h * a.light + f * b.light + g * c.light,
                       h * a.edge + f * b.edge + g * c.edge,
                       a.part};
            }
        }
    }
    template <typename Sample> void sheet(int part, int rows, int columns, Sample at) {
        std::vector<Surface> points((rows + 1) * (columns + 1));
#pragma omp parallel for
        for (int i = 0; i <= rows; i++) {
            for (int j = 0; j <= columns; j++) {
                float u = float(i) / rows, v = float(j) / columns;
                V p = at(u, v);
                V normal = unit(cross(at(min(1.f, u + .0003f), v) - at(max(0.f, u - .0003f), v),
                                      at(u, v + .0004f) - at(u, v - .0004f)));
                V view = unit(cam.eye - p);
                if (dot(normal, view) < 0) {
                    normal *= -1;
                }
                V q = cam.project(p);
                float key = sat(dot(normal, {-.38f, .88f, -.34f}));
                float edge = 1 - sat(dot(view, normal));
                float heightOverDepth = whale.t >= 14 ? p.y / q.z : 1.f;
                points[i * (columns + 1) + j] = {(1 + q.x) * width / 2,
                                                 (height - q.y * width) / 2,
                                                 q.z,
                                                 u,
                                                 v,
                                                 key,
                                                 edge,
                                                 heightOverDepth,
                                                 part};
            }
        }
        for (int i = 0; i < rows; i++) {
            for (int j = 0; j < columns; j++) {
                int k = i * (columns + 1) + j;
                triangle(points[k], points[k + 1], points[k + columns + 1]);
                triangle(points[k + columns + 1], points[k + 1], points[k + columns + 2]);
            }
        }
    }

    void build() {
        sheet(0, 340, 160, [&](float u, float v) { return whale.body(u, v); });
        for (int sign : {1, -1}) {
            sheet(1, 120, 38, [&](float u, float v) { return whale.fin(u, v, sign); });
            sheet(2, 120, 38, [&](float u, float v) { return whale.fluke(u, v, sign); });
        }
    }

    V shade(Fragment f) const;
};

V Skin::shade(Fragment f) const {
    float u = f.u, v = f.v, t = whale.t;
    bool body = f.part == 0;
    float y = sinf(TAU * (v - .5f));
    float belly = body ? ss(.24f - .31f * ss(.06f, .24f, u), -.133f, y) * ss(.65f, .34f, u) : .25f;
    float ribs = body ? sq(sinf(29 * TAU * v + 5 * u)) : .5f;
    float rim = sq(f.edge);
    float m = fractal({u * 19, v * 9, 3.41f}, 4);
    float key = f.light * (.39f + .93f * m);
    V cobalt(.008f, .057f, .24f), silver(.33f, .77f, 1.08f);
    V deep = V(.003f, .017f, .046f) + key * cobalt + .27f * rim * ice;
    V base = mix(deep, silver * (.16f + .64f * key + .24f * ribs), belly);
    float X = u * (body ? 158 : 49), Y = v * (body ? 53 : 12);
    uint32_t cell = uint32_t(floorf(X)) * 157 + uint32_t(floorf(Y)) * 20261u;
    float k = rnd(cell), flash = rnd(cell + 3);
    float glyph = type.sample((floorf(k * 16) + 1 - fract(X)) / 16, 1 - fract(Y));
    float pulse = glow((u - fract((t - 11.7f) * .32f)) * 21);
    float gate = ss(.41f, .88f, m + .59f * flash);
    float shimmer = glow((tri(Y) - .89f) * 27) * .19f + glow((tri(X * 2) - .95f) * 32) * .125f;
    V code = mix(V(.045f, .48f, .98f), V(.61f, .94f, 1.23f), k);
    if (k > .946f) {
        code = V(1, .34f, .085f);
    }
    base += code * (glyph * (.48f + 2.8f * flash + pulse * 2.15f) + shimmer) * gate;
    base += silver * (.055f * key + .012f + 1.15f * rim) * (.52f + .72f * rnd(cell + 42));
    base *= .40f + .4f * rim;
    if (body) {
        float mouth = .24f - .29f * ss(.045f, .211f, u);
        base *= 1 - .96f * ss(.055f, .009f, abs(y - mouth)) * ss(.228f, .18f, u);
        float eye = sqrtf(sq((u - .214f) * 108) + sq((v - .488f) * 60));
        base = mix(base, V(.003f, .013f, .025f), ss(2.2f, 1.1f, eye));
        float a = atan2f((v - .488f) * 60, (u - .214f) * 108);
        float iris = .68f + .25f * sinf(a * 42 + eye * 4) + .17f * cosf(a * 81);
        float opening = .41f - .23f * ss(11.93f, 12.94f, t);
        base += fire * (glow((eye - .72f) * 26) * 2.35f +
                        iris * ss(opening, opening + .07f, eye) * ss(.86f, .53f, eye));
        base += V(.57f, .79f, 1) * glow((eye - .48f) * 58) * ss(.4f, .29f, opening) * iris;
        base *= .26f + .74f * ss(-.87f, .45f, eye - opening);
        base += ice * glow((eye - .98f) * 31) * .92f;
        base += V(3.3f) * gaussian((u - .212f) * 1120) * gaussian((v - .493f) * 484);
    }
    return base;
}
