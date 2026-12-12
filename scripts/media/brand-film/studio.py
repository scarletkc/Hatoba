"""Perspective stage with a depth-aware lens and a type layer at delivery resolution."""

import subprocess
import sys
from functools import lru_cache
from io import BytesIO
from pathlib import Path

import cv2
import moderngl as gl
import numpy as np
from fontTools.ttLib import TTFont
from PIL import Image, ImageDraw, ImageFont

from solid import ocean, pier, plate
from solid import transform as M

BASE = Path(__file__).resolve().parent
ROOT = BASE.parents[2]
SHOTS = ROOT / "apps/site/src/assets/screenshots/zh-CN"
ARCHIVO = ROOT / "apps/site/node_modules/@fontsource-variable/archivo/files/archivo-latin-wdth-normal.woff2"
NIGHT = (0.013, 0.016, 0.024)
CHROME = (0.84, 0.88, 0.965)
PAPER = (0.959, 0.962, 0.971)
WHITE = (0.985, 0.989, 1.0)
BLUE = (0.045, 0.23, 1.16)


def shader(name):
    return (BASE / name).read_text()


@lru_cache(None)
def font(size, weight, width, chinese):
    if chinese:
        file = "NotoSansCJK-" + ("Bold" if weight >= 600 else "Regular") + ".ttc"
        return ImageFont.truetype(file, size, index=2)
    data = BytesIO()
    face = TTFont(ARCHIVO)
    face.flavor = None
    face.save(data)
    data.seek(0)
    result = ImageFont.truetype(data, size)
    result.set_variation_by_axes([weight, width])
    return result


def typeset(s, weight, width, tracking):
    em = 320
    seq = []
    x = 0
    for ch in s:
        f = font(em, weight, width, ord(ch) > 255)
        seq.append((x, ch, f))
        x += f.getlength(ch) + tracking * em
    im = Image.new("L", (int(x + em * 0.44), round(1.42 * em)))
    draw = ImageDraw.Draw(im)
    for x, ch, f in seq:
        draw.text((x + 0.22 * em, em), ch, 255, font=f, anchor="ls")
    bounds = im.getbbox()
    return im.crop((bounds[0] - 2, bounds[1] - 2, bounds[2] + 2, bounds[3] + 2))


class Studio:
    def __init__(self, width):
        self.w, self.h = width, width * 9 // 16
        self.ctx = ctx = gl.create_standalone_context(**({"backend": "egl"} if sys.platform == "linux" else {}))
        self.color = ctx.texture((self.w, self.h), 4, dtype="f2")
        self.color.filter = gl.LINEAR_MIPMAP_LINEAR, gl.LINEAR
        self.color.repeat_x = self.color.repeat_y = False
        self.resolved = ctx.framebuffer([self.color])
        self.stage = ctx.framebuffer(
            [ctx.renderbuffer(self.color.size, samples=4, dtype="f2")],
            ctx.depth_renderbuffer(self.color.size, samples=4),
        )
        self.result = ctx.simple_framebuffer(self.color.size, components=4)
        self.mat = ctx.program(vertex_shader=shader("surface.vert"), fragment_shader=shader("surface.frag"))
        self.lens = ctx.program(vertex_shader=shader("screen.vert"), fragment_shader=shader("lens.frag"))
        self.screen = ctx.vertex_array(self.lens, [])
        self.text = ctx.program(vertex_shader=shader("screen.vert"), fragment_shader=shader("type.frag"))
        self.layer = ctx.vertex_array(self.text, [])
        self.fibre = ctx.program(vertex_shader=shader("thread.vert"), fragment_shader=shader("thread.frag"))
        self.loom = ctx.vertex_array(self.fibre, [])
        self.field = ctx.program(vertex_shader=shader("field.vert"), fragment_shader=shader("field.frag"))
        self.field["badge"].value = 1
        self.pins = ctx.vertex_array(self.field, [])
        self.meshes = {}
        self.textures = {}
        self.glyphs = {}
        self.captions = []
        # Use the site's SVG rasterizer so the end card follows the shipping icon, including its mask.
        icon = subprocess.check_output(
            [
                "node",
                "-e",
                """require("sharp")("../desktop/src-tauri/app-icon.svg").resize(1536,1536)
              .raw().toBuffer().then(data => process.stdout.write(data))""",
            ],
            cwd=ROOT / "apps/site",
        )
        self.official = ctx.texture((1536, 1536), 4, icon)
        self.official.build_mipmaps()
        self.official.filter = gl.LINEAR_MIPMAP_LINEAR, gl.LINEAR
        self.official.use(1)
        self.mat["badge"].value = 1
        self.dummy = ctx.texture((1, 1), 3, b"\0\0\0")
        ctx.blend_func = gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA
        print(ctx.info["GL_RENDERER"], self.color.size, flush=True)

    def begin(self, t, bg=NIGHT, light=None, focus=24, aperture=0, fade=1, bloom=0.13):
        self.stage.use()
        self.ctx.enable_only(gl.DEPTH_TEST | gl.CULL_FACE)
        self.stage.clear(*bg, 65)
        self.dummy.use()
        self.mat["time"].value = t
        self.mat["light"].value = light if light is not None else t
        self.lens["focus"].value = (focus, aperture * self.w / 1920)
        self.lens["seed"].value = (t * 0.79) % 1
        self.lens["fade"].value = fade
        self.lens["bloom"].value = bloom
        self.captions.clear()
        self.draw(plate(48, 32, 2, 0.1, 0.02), M(z=-30), 0, bg)

    def draw(self, mesh, matrix, material=1, tint=CHROME, picture=None, crop=(0, 0, 1, 1)):
        vertices, idx = mesh
        key = id(vertices)
        if key not in self.meshes:
            geo = self.ctx.vertex_array(
                self.mat, [(self.ctx.buffer(vertices), "3f 3f", "point", "normal")], self.ctx.buffer(idx)
            )
            self.meshes[key] = geo, tuple(np.ptp(vertices[:, :2], axis=0))
        vao, size = self.meshes[key]
        self.mat["model"].write(matrix.T.copy())
        self.mat["size"].value = size
        self.mat["material"].value = material
        self.mat["tint"].value = tint
        if picture:
            if picture not in self.textures:
                pic = cv2.imread(str(SHOTS / (picture + ".png")))
                texture = self.ctx.texture((pic.shape[1], pic.shape[0]), 3, cv2.cvtColor(pic, cv2.COLOR_BGR2RGB))
                texture.build_mipmaps()
                texture.filter = gl.LINEAR_MIPMAP_LINEAR, gl.LINEAR
                self.textures[picture] = texture
            self.textures[picture].use()
            self.mat["crop"].value = crop
        vao.render()

    def threads(self, t, transform, strength=1, stream=False):
        self.ctx.enable_only(gl.BLEND)
        self.ctx.blend_func = gl.ONE, gl.ONE
        self.fibre["model"].write(transform.T.copy())
        self.fibre["time"].value = t
        self.fibre["mode"].value = int(stream)
        self.fibre["pixels"].value = self.w
        self.fibre["strength"].value = strength
        self.loom.render(gl.TRIANGLE_STRIP, vertices=802, instances=224)
        self.ctx.blend_func = gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA
        self.ctx.enable_only(gl.DEPTH_TEST | gl.CULL_FACE)

    def particles(self, t, transform):
        self.field["time"].value = t
        self.field["model"].write(transform.T.copy())
        self.pins.render(gl.TRIANGLE_STRIP, vertices=4, instances=224 * 160)

    def icon(self, m, spread=0):
        self.draw(plate(4.04, 4.04, 0.954, 0.44, 0.106), m @ M(z=-0.27 - spread * 0.52), 1, (0.49, 0.57, 0.69))
        self.draw(plate(4.0, 4.0, 0.93, 0.27, 0.09), m @ M(z=-0.027), 5)
        self.draw(pier(), m @ M(z=0.24 + spread * 0.66), 1, (1.0, 1.04, 1.16))
        self.draw(ocean(), m @ M(z=0.448 + spread * 1.1), 6, BLUE)

    def glyph(self, s, weight, width, tracking):
        key = (s, weight, width, tracking)
        if key in self.glyphs:
            return self.glyphs[key]
        mask = typeset(*key)
        tex = self.ctx.texture(mask.size, 1, mask.tobytes())
        tex.build_mipmaps()
        tex.repeat_x = tex.repeat_y = False
        self.glyphs[key] = tex
        return tex

    def title(
        self,
        s,
        x,
        y,
        w,
        color=WHITE,
        opacity=1,
        weight=660,
        width=100,
        tracking=-0.046,
        reveal=1,
        blur=0,
        end=None,
    ):
        if opacity <= 0 or w <= 0 or reveal <= 0:
            return
        tex = self.glyph(s, weight, width, tracking)
        self.captions.append(
            (tex, (x, y, w, w * tex.height / tex.width), color, end or color, (opacity, reveal, blur))
        )

    def mark(self, x, y, side, opacity=1):
        length = side * 1024 / 896
        self.captions.append((self.official, (x, y, length, length), WHITE, WHITE, (opacity, 1, 0)))

    def finish(self):
        self.ctx.enable_only(0)
        self.ctx.copy_framebuffer(self.resolved, self.stage)
        self.result.use()
        self.color.use()
        self.color.build_mipmaps(max_level=6)
        self.color.filter = gl.LINEAR_MIPMAP_LINEAR, gl.LINEAR
        self.screen.render(vertices=3)
        self.ctx.enable(gl.BLEND)
        for tex, area, color, end, effect in self.captions:
            tex.use()
            self.text["colorImage"].value = tex is self.official
            self.text["area"].value = area
            self.text["ink"].value = color
            self.text["endInk"].value = end
            self.text["effect"].value = effect
            self.layer.render(vertices=3)
        buf = self.result.read(components=4, alignment=1)
        return np.frombuffer(buf, dtype=np.uint8).reshape(self.h, self.w, 4)[::-1]
