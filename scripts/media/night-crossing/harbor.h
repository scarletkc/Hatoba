#pragma once
#include "../port-22/water.h"
#include <embree4/rtcore.h>

constexpr V amber(1, .39f, .088f), navy(.006f, .013f, .026f), slate(.032f, .066f, .106f);
constexpr V beacon(10, 12, 42);
struct Face {
    V a, b, c, color;
    bool paper;
};
struct Harbor {
    std::vector<Face> faces;
    V boat;
    float pitch, roll;

    void tri(V a, V b, V c, V color, bool paper = false) { faces.push_back({a, b, c, color, paper}); }
    void quad(V a, V b, V c, V d, V col) {
        tri(a, b, c, col);
        tri(a, c, d, col);
    }
    void box(V center, V size, V col) {
        V a(size.x * .5f, 0, 0), b(0, size.y * .5f, 0), d(0, 0, size.z * .5f);
        auto side = [&](V p, V u, V v, float light) {
            quad(p - u - v, p + u - v, p + u + v, p - u + v, col * light);
        };
        for (float s : {-1.f, 1.f}) {
            side(center + a * s, b, d, s > 0 ? .44f : 1.2f);
            side(center + d * s, a, b, .78f);
            side(center + b * s, a, d, 1.6f);
        }
    }
    void round(V p, float h, float r, float end, V col, int count = 32, float phase = 0) {
        auto spoke = [&](int j) {
            float a = phase + TAU * j / count;
            return V(sinf(a), 0, cosf(a));
        };
        V q = p + V(0, h, 0);
        for (int i = 0; i < count; i++) {
            V a = spoke(i), b = spoke(i + 1);
            float lambert = max(0.f, dot(unit(a + b), V(-.92f, 0, -.39f)));
            V shade = col * (V(.21f, .32f, .51f) + V(1, .82f, .57f) * lambert);
            quad(p + a * r, p + b * r, q + b * end, q + a * end, shade);
            if (end > 0)
                tri(q, q + a * end, q + b * end, col * 1.3f);
            tri(p, p + a * r, p + b * r, col * .18f);
        }
    }
    void fold(const Ocean &sea, float time) {
        float z = (time - 13) * 1.55f;
        auto surface = [&](float u, float v) { return sea.sample(u, z + v).height; };
        boat = V(0, .52f * surface(0, 0) + .24f * (surface(0, -.85f) + surface(0, .85f)), z);
        roll = .8f * (surface(.48f, 0) - surface(-.48f, 0));
        pitch = .54f * (surface(0, -.92f) - surface(0, .92f));
        auto world = [&](V v) {
            spin(v.x, v.y, roll);
            spin(v.y, v.z, pitch);
            return v + boat;
        };
        auto crease = [&](V a, V b, V c, V tint) { tri(world(a), world(b), world(c), tint, true); };
        for (float side : {-1.f, 1.f}) {
            V waist(.555f * side, .295f, 0), stern(0, .86f, -1.84f), bow(0, .86f, 1.84f);
            V back(.41f * side, -.17f, -.92f), front(.41f * side, -.17f, .92f);
            crease(stern, back, waist, {.62f, .31f, .113f});
            crease(waist, front, bow, {.95f, .67f, .29f});
            crease(waist, back, front, {.75f, .45f, .175f});
            V peak(0, 1.43f, 0), mid(.38f * side, .02f, 0);
            for (float s : {-1.f, 1.f}) {
                V corner(0, .05f, 1.25f * s);
                crease(peak, mid, corner, s > 0 ? V(1.4f, .82f, .32f) : V(.81f, .29f, .068f));
                crease(s > 0 ? bow : stern, corner, s > 0 ? front : back, V(.61f, .17f, .028f));
            }
            crease(back, front, V(-.41f * side, -.17f, .92f * side), amber * .38f);
        }
    }
    void lighthouse() {
        auto ring = [&](float y, float h, float r, float top, V tint) {
            round({10, y, 42}, h, r, top, tint, 64);
        };
        V ivory(.42f, .43f, .42f), red(.26f, .028f, .012f);
        ring(1, 2.1f, 2, 1.83f, slate);
        ring(3.1f, .22f, 1.92f, 1.92f, navy);
        for (int i = 0; i < 5; i++) {
            float r = 1.68f - .155f * i, y = 3.32f + i * 1.46f;
            ring(y, 1.46f, r, r - .155f, i % 2 ? red : ivory);
            if (i % 2 == 0) {
                for (float angle : {0.f, -PI * .5f}) {
                    V n(sinf(angle), 0, -cosf(angle));
                    V p = V(10, y + .58f, 42) + n * (r - .047f);
                    box(p, V(.32f, .68f, .32f), navy);
                    box(p + n * .035f, V(.26f, .54f, .26f), amber * 2.7f);
                    box(p + n * .064f, V(.23f, .034f, .23f), navy);
                }
            }
        }
        ring(10.62f, .46f, .95f, 1.62f, navy);
        ring(11.08f, .12f, 1.63f, 1.63f, red);
        ring(11.2f, .18f, 1, 1, navy);
        ring(11.38f, 1.34f, .5f, .5f, amber * 9);
        ring(12.72f, .14f, 1.18f, 1.18f, navy);
        ring(12.86f, .84f, 1.21f, .17f, red);
        ring(13.7f, .17f, .21f, .16f, navy);
        ring(13.87f, .94f, .055f, .018f, navy);
        for (int j = 0; j < 32; j++) {
            auto rail = [](int i) { return V(sinf(i * TAU / 32), 0, cosf(i * TAU / 32)); };
            V n = rail(j);
            if (j % 4 == 0)
                box(beacon + .92f * n, V(.065f, 1.55f, .065f), navy);
            if (j % 2 == 0)
                box(beacon + 1.49f * n - V(0, .48f, 0), V(.04f, .68f, .04f), navy);
            for (float dy : {-.17f, -.52f}) {
                V a = beacon + n * 1.49f + V(0, dy, 0), b = a + (rail(j + 1) - n) * 1.49f;
                quad(a, b, b + V(0, .042f, 0), a + V(0, .042f, 0), navy);
            }
        }
    }
    void coast(float t) {
        for (int i = 0; i < 130; i++) {
            float angle = rnd(i) * TAU, r = 2 + 4 * rnd(i + 200);
            float h = (7 - r) * .48f + .58f * rnd(i + 511);
            round({10 + r * sinf(angle), -1, 42 + r * cosf(angle)}, h + 1, 1.6f, .3f + rnd(i + 70),
                  slate * (.21f + .45f * rnd(i + 92)), 6, angle);
        }
        for (int i = 0; i < 72; i++) {
            float x = 13 + rnd(i + 13) * 14, z = 39 + 9 * rnd(i + 42), h = 1.5f + 4 * rnd(i + 56);
            round({x, -1, z}, 2, 2, 1, slate * .37f, 6);
            for (int j = 0; j < 4; j++)
                round({x, .7f + j * h * .19f, z}, h * .52f, h * (.19f - j * .032f), 0, navy * .54f, 7);
        }
        for (int j = 0; j < 4; j++) {
            float y = j * .88f, z = 51 + 6 * j;
            box({-4, y - .52f, z}, {92, 1.5f, 7}, slate * .48f);
            for (int i = 0; i < 20; i++) {
                int id = j * 20 + i;
                float x = i * 4.45f - 46, h = 1.65f + 2.4f * rnd(id + 72), u = z + 1.78f * rnd(id + 144);
                V roof = V(.062f, .052f, .074f) * (.45f + rnd(id + 99));
                box({x, y + h * .5f, u}, {3.65f, h, 3.5f}, slate * (.35f + .5f * rnd(id + 811)));
                V e(x, y + h, u), a(2.07f, 0, 0), b(0, 0, 2), top(0, 1.4f, 0);
                for (float s : {-1.f, 1.f}) {
                    tri(e + s * b - a, e + s * b + a, e + s * b + top, navy * 2);
                    quad(e + s * a - b, e + s * a + b, e + b + top, e - b + top, roof * (1 - .52f * s));
                }
                box(e + V(.96f, .75f, .67f), {.35f, 1.8f, .41f}, navy);
                float light = ss(0, .46f, t - 14.1f - abs(x - 10) * .065f - j * .31f - rnd(id + 75) * .68f);
                for (int k = 0; k < 4; k++) {
                    V window(x - 1.17f + .78f * k, y + h * .57f, u - 1.76f);
                    box(window, {.44f, .83f, .08f}, amber * (.008f + light * 9 * rnd(id * 4 + k)));
                    box(window, {.46f, .043f, .11f}, navy);
                }
            }
        }
        for (int side : {-1, 1}) {
            float x = side * 3.5f;
            box({x, .6f, 36}, {1.6f, .38f, 22}, V(.082f, .051f, .034f));
            for (int i = 0; i < 8; i++) {
                V post(x - side * .6f, -.72f, 25.3f + 3 * i);
                round(post, 2, .18f, .18f, navy, 9);
                float on = ss(0, .32f, t - 13.45f - i * .18f);
                round(post + V(0, 2, 0), .43f, .13f, .13f, amber * (on * 6 + .03f), 12);
                round(post + V(0, 2.43f, 0), .18f, .24f, .04f, navy, 12);
            }
        }
    }
    RTCScene scene;
    Harbor(RTCDevice device, const Ocean &sea, float time) {
        fold(sea, time);
        if (time >= 8) {
            lighthouse();
            coast(time);
        }
        scene = rtcNewScene(device);
        rtcSetSceneBuildQuality(scene, RTC_BUILD_QUALITY_LOW);
        RTCGeometry mesh = rtcNewGeometry(device, RTC_GEOMETRY_TYPE_TRIANGLE);
        auto points = static_cast<V *>(rtcSetNewGeometryBuffer(
            mesh, RTC_BUFFER_TYPE_VERTEX, 0, RTC_FORMAT_FLOAT3, sizeof(V), 3 * faces.size()));
        auto indices = static_cast<unsigned *>(
            rtcSetNewGeometryBuffer(mesh, RTC_BUFFER_TYPE_INDEX, 0, RTC_FORMAT_UINT3, 12, faces.size()));
        for (size_t i = 0; i < faces.size(); i++) {
            points[3 * i] = faces[i].a;
            points[3 * i + 1] = faces[i].b;
            points[3 * i + 2] = faces[i].c;
            for (int j = 0; j < 3; j++)
                indices[3 * i + j] = 3 * i + j;
        }
        rtcCommitGeometry(mesh);
        rtcAttachGeometry(scene, mesh);
        rtcReleaseGeometry(mesh);
        rtcCommitScene(scene);
    }
    ~Harbor() { rtcReleaseScene(scene); }

    bool hit(V o, V d, float &limit, V &col) const {
        RTCRayHit ray{};
        ray.ray = {o.x, o.y, o.z, .001f, d.x, d.y, d.z, 0, limit, ~0u, 0, 0};
        ray.hit.geomID = RTC_INVALID_GEOMETRY_ID;
        rtcIntersect1(scene, &ray);
        if (ray.hit.geomID == RTC_INVALID_GEOMETRY_ID)
            return false;
        limit = ray.ray.tfar;
        auto &face = faces[ray.hit.primID];
        col = face.color;
        if (face.paper) {
            float u = ray.hit.u, v = ray.hit.v;
            V p = o + d * ray.ray.tfar - boat;
            spin(p.y, p.z, -pitch);
            spin(p.x, p.y, -roll);
            float fiber =
                .775f + .16f * noise(p * 97) + .17f * noise(p * 430) + .11f * noise(p * V(121, 562, 80));
            float seam = ss(.009f, .001f, min(min(u, v), 1 - u - v));
            col *= fiber * (.28f + glow(p.z * 1.75f) * glow((p.y - .38f) * 2.5f));
            col += seam * V(.53f, .27f, .122f);
        } else {
            V p = o + limit * d;
            if (abs(p.z - 42) < 2 && abs(p.x - 10) < 2 && p.y > 3.2f && p.y < 10.55f) {
                float seam = ss(.455f, .5f, abs(fract(p.y * 4) - .5f));
                col *= .73f + .32f * noise(p * 30) + .13f * noise(p * 6) - .08f * seam;
                col *= 1 - .74f * ss(9.9f, 10.56f, p.y);
            }
            col = mix(col, V(.02f, .061f, .135f), .34f * ss(19, 72, ray.ray.tfar));
        }
        return true;
    }
};
