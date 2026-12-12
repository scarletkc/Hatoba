#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <vector>

using std::abs;
using std::max;
using std::min;
constexpr float PI = 3.141592654f;
constexpr float TAU = 2 * PI;
inline float sat(float x) {
    return min(1.f, max(0.f, x));
}
inline float sq(float x) {
    return x * x;
}
inline float fract(float x) {
    return x - floorf(x);
}
inline float tri(float x) {
    return abs(fract(x) - .5f) * 2;
}
inline float ss(float a, float b, float x) {
    float h = sat((x - a) / (b - a));
    return h * h * (3 - 2 * h);
}
inline float glow(float x) {
    return 1 / (1 + x * x);
}
inline float gaussian(float x) {
    return expf(-x * x);
}
inline uint32_t hash32(uint32_t v) {
    v ^= v >> 16;
    v *= 0x7feb352du;
    v ^= v >> 15;
    v *= 0x846ca68bu;
    return v ^ (v >> 16);
}
inline float rnd(uint32_t i) {
    return float(hash32(i) >> 8) * (1.f / 16777216);
}
struct V {
    float x = 0, y = 0, z = 0;
    constexpr V() = default;
    constexpr V(float x, float y, float z) : x(x), y(y), z(z) {}
    constexpr V(float v) : x(v), y(v), z(v) {}
    V operator+(V b) const { return {x + b.x, y + b.y, z + b.z}; }
    V operator-(V b) const { return {x - b.x, y - b.y, z - b.z}; }
    V operator*(V b) const { return {x * b.x, y * b.y, z * b.z}; }
    V operator*(float a) const { return {x * a, y * a, z * a}; }
    V operator/(float a) const { return (*this) * (1 / a); }
    V &operator+=(V b) { return *this = *this + b; }
    V &operator*=(float a) { return *this = *this * a; }
};
inline V operator*(float a, V b) {
    return b * a;
}
inline V positive(V a) {
    return V(max(0.f, a.x), max(0.f, a.y), max(0.f, a.z));
}
inline float dot(V a, V b) {
    return a.x * b.x + a.y * b.y + a.z * b.z;
}
inline V cross(V a, V b) {
    return {a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x};
}
inline float len(V a) {
    return sqrtf(dot(a, a));
}
inline V unit(V a) {
    return a * (1 / sqrtf(max(dot(a, a), 1.e-16f)));
}
inline V reflect(V a, V b) {
    return a - 2 * dot(a, b) * b;
}
template <class T> inline T mix(T a, T b, float t) {
    return a + (b - a) * t;
}
inline void spin(float &x, float &y, float rad) {
    float c = cosf(rad), s = sinf(rad), w = c * x - s * y;
    y = s * x + c * y;
    x = w;
}
struct Camera {
    V eye, fwd, right, up;
    float scale;
    Camera(V from, V to, float lens, float roll = 0) : eye(from), fwd(unit(to - from)), scale(lens) {
        V side = unit(cross(V(0, 1, 0), fwd));
        right = side * cosf(roll) + cross(fwd, side) * sinf(roll);
        up = cross(fwd, right);
    }
    V ray(float u, float v) const { return unit(scale * fwd + u * right + v * up); }
    V project(V p) const {
        V delta = p - eye;
        float w = dot(delta, fwd);
        return {scale * dot(delta, right) / w, scale * dot(delta, up) / w, w};
    }
};
struct Texture {
    const float *map = nullptr;
    int w, h;
    float sample(float u, float v) const {
        if (u < 0 || u >= 1 || v < 0 || v >= 1) {
            return 0;
        }
        return map[int(v * h) * w + int(u * w)];
    }
};
float noise(V p) {
    int x = floorf(p.x), y = floorf(p.y), z = floorf(p.z);
    auto h = uint32_t(x) + uint32_t(y) * 349u + uint32_t(z) * 247693u;
    float a = ss(0, 1, p.x - x), b = ss(0, 1, p.y - y), c = ss(0, 1, p.z - z);
    auto layer = [&](uint32_t j) {
        return mix(mix(rnd(j), rnd(j + 1), a), mix(rnd(j + 349), rnd(j + 350), a), b);
    };
    return mix(layer(h), layer(h + 247693u), c);
}
float fractal(V p, int count) {
    float a = .5f, result = 0;
    for (int i = 0; i < count; i++) {
        result += noise(p) * a;
        p = 2.06f * V(.8f * p.y - .6f * p.z, .6f * p.y + .8f * p.z, p.x) + V(47, 31, 18);
        a *= .507f;
    }
    return result;
}

constexpr V ice(.28f, .74f, 1.f), fire(1, .25f, .041f);
struct Weather {
    float sun = .21f, night = 0;
    V sky(V d, float time) const;
};
