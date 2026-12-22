"""Blender scene: a paper-coloured studio, a cloud of balls, and a camera."""

import bpy
import numpy as np
from mathutils import Quaternion, Vector


def linear(code):
    """An `#rrggbb` colour in the linear light that Blender's nodes take."""
    s = [int(code[i : i + 2], 16) / 255 for i in (1, 3, 5)]
    return (*[c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in s], 1)


PAPER_HIGH = "#d3c7af"
PAPER_LOW = "#ece3d0"
INK = ["#06183a", "#0d2c5c", "#174a86", "#3d7fb4"]
FOAM = "#fffaf0"
ORANGE = "#fb7600"


class Nodes:
    """Shorter calls for wiring a node tree."""

    def __init__(self, tree):
        self.tree = tree
        tree.nodes.clear()

    def add(self, kind, inputs=(), out=0, **options):
        node = self.tree.nodes.new(kind)
        for key, value in options.items():
            setattr(node, key, value)
        for key, value in dict(inputs).items():
            if isinstance(value, bpy.types.NodeSocket):
                self.tree.links.new(value, node.inputs[key])
            else:
                node.inputs[key].default_value = value
        return node.outputs[out] if len(node.outputs) else node

    def math(self, op, a, b=0.0, c=0.0, clamp=False):
        return self.add("ShaderNodeMath", {0: a, 1: b, 2: c}, operation=op, use_clamp=clamp)

    def mix(self, factor, a, b):
        return self.add("ShaderNodeMix", {0: factor, 6: a, 7: b}, 2, data_type="RGBA")

    def ramp(self, value, stops):
        node = self.tree.nodes.new("ShaderNodeValToRGB")
        self.tree.links.new(value, node.inputs[0])
        while len(node.color_ramp.elements) < len(stops):
            node.color_ramp.elements.new(0.5)
        for element, (at, color) in zip(node.color_ramp.elements, stops):
            element.position, element.color = at, color
        return node.outputs[0]


class Studio:
    def __init__(self, width, height, samples=64, denoiser="OPTIX"):
        for kind in (bpy.data.objects, bpy.data.materials, bpy.data.worlds):
            for thing in list(kind):
                kind.remove(thing)
        prefs = bpy.context.preferences.addons["cycles"].preferences
        prefs.compute_device_type = "OPTIX"
        prefs.get_devices()
        for device in prefs.devices:
            device.use = device.type == "OPTIX"
        self.scene = scene = bpy.context.scene
        render, cycles = scene.render, scene.cycles
        render.engine = "CYCLES"
        render.resolution_x, render.resolution_y = width, height
        render.use_persistent_data = True
        render.image_settings.file_format = "BMP"
        render.image_settings.color_mode = "RGB"
        render.dither_intensity = 1
        render.use_motion_blur = True
        render.motion_blur_shutter = 0.5
        scene.view_settings.view_transform = "Khronos PBR Neutral"
        cycles.device = "GPU"
        cycles.samples = samples
        cycles.use_adaptive_sampling = True
        cycles.adaptive_threshold = 0.015
        cycles.use_denoising = True
        cycles.denoiser = denoiser
        cycles.denoising_use_gpu = True
        cycles.max_bounces = 5
        cycles.diffuse_bounces = 3
        cycles.glossy_bounces = 3
        cycles.caustics_reflective = cycles.caustics_refractive = False
        self.knobs = {}
        self._sky()
        self._floor()
        self._lights()
        lens = bpy.data.cameras.new("camera")
        lens.sensor_fit = "VERTICAL"
        lens.sensor_height = 24
        lens.clip_start, lens.clip_end = 0.05, 20000
        self.camera = bpy.data.objects.new("camera", lens)
        self.camera.rotation_mode = "QUATERNION"
        scene.collection.objects.link(self.camera)
        scene.camera = self.camera
        self.clouds = {}

    def _knob(self, nodes, name, value):
        """A number that shots set, shared by every material that uses it."""
        node = nodes.tree.nodes.new("ShaderNodeValue")
        node.outputs[0].default_value = value
        self.knobs.setdefault(name, []).append(node.outputs[0])
        return node.outputs[0]

    def set(self, **values):
        for name, value in values.items():
            for socket in self.knobs[name]:
                socket.default_value = value

    def _backdrop(self, nodes):
        """The colour behind everything, by height in the picture."""
        window = nodes.add("ShaderNodeTexCoord", out=5)
        y = nodes.add("ShaderNodeSeparateXYZ", {0: window}, 1)
        day = nodes.ramp(y, [(0, linear(PAPER_LOW)), (1, linear(PAPER_HIGH))])
        night = nodes.ramp(y, [(0.25, linear("#24408a")), (1, linear("#0d1735"))])
        return nodes.mix(self._knob(nodes, "night", 0.0), day, night)

    def _sky(self):
        world = bpy.data.worlds.new("sky")
        self.scene.world = world
        world.use_nodes = True
        nodes = Nodes(world.node_tree)
        seen = nodes.add("ShaderNodeLightPath")
        color = nodes.mix(self._knob(nodes, "night", 0.0), linear("#fff8ec"), linear("#5f7fc4"))
        dome = nodes.add("ShaderNodeBackground", {0: color, 1: self._knob(nodes, "dome", 0.75)})
        back = nodes.add("ShaderNodeBackground", {0: self._backdrop(nodes), 1: 1.0})
        nodes.add(
            "ShaderNodeOutputWorld", {0: nodes.add("ShaderNodeMixShader", {0: seen, 1: dome, 2: back})}
        )

    def _haze(self, nodes, surface):
        """Fade a surface into the backdrop with distance from the camera."""
        distance = nodes.add("ShaderNodeCameraData", out=2)
        near, far = self._knob(nodes, "haze_near", 300.0), self._knob(nodes, "haze_far", 1500.0)
        depth = nodes.math("DIVIDE", nodes.math("SUBTRACT", distance, near), nodes.math("SUBTRACT", far, near))
        depth = nodes.add("ShaderNodeMapRange", {0: depth}, interpolation_type="SMOOTHSTEP")
        depth = nodes.math("MULTIPLY", depth, nodes.add("ShaderNodeLightPath"))
        glow = nodes.add("ShaderNodeEmission", {0: self._backdrop(nodes), 1: 1.0})
        return nodes.add("ShaderNodeMixShader", {0: depth, 1: surface, 2: glow})

    def _material(self, name, build):
        material = bpy.data.materials.new(name)
        material.use_nodes = True
        nodes = Nodes(material.node_tree)
        nodes.add("ShaderNodeOutputMaterial", {0: self._haze(nodes, build(nodes))})
        return material

    def _floor(self):
        bpy.ops.mesh.primitive_plane_add(size=30000)
        self.floor = bpy.context.object

        def paper(nodes):
            night = self._knob(nodes, "night", 0.0)
            color = nodes.mix(night, linear("#dcd7cc"), linear("#24408a"))
            return nodes.add(
                "ShaderNodeBsdfPrincipled", {"Base Color": color, "Roughness": 0.6, "Specular IOR Level": 0.25}
            )

        self.floor.data.materials.append(self._material("paper", paper))

    def _lights(self):
        lamp = bpy.data.lights.new("sun", "SUN")
        lamp.energy, lamp.angle = 3.2, 0.09
        lamp.color = (1, 0.95, 0.88)
        self.sun = bpy.data.objects.new("sun", lamp)
        self.scene.collection.objects.link(self.sun)
        self.aim_sun(-0.6, 0.35, 0.75)

    def aim_sun(self, x, y, z):
        """Point the light so that it comes from this direction."""
        self.sun.rotation_mode = "QUATERNION"
        self.sun.rotation_quaternion = Vector((x, y, z)).to_track_quat("Z", "Y")

    def balls(self, name, count, radius=0.5, orange=False):
        cloud = bpy.data.pointclouds.new(name)
        cloud.resize(count)
        thing = bpy.data.objects.new(name, cloud)
        self.scene.collection.objects.link(thing)
        kinds = {"radius": "FLOAT", "tint": "FLOAT", "foam": "FLOAT", "velocity": "FLOAT_VECTOR"}
        for key, kind in kinds.items():
            if key not in cloud.attributes:
                cloud.attributes.new(key, kind, "POINT")
        cloud.attributes["radius"].data.foreach_set("value", np.full(count, radius, "f"))
        tint = np.random.default_rng(7).random(count).astype("f")
        cloud.attributes["tint"].data.foreach_set("value", tint)

        def glaze(nodes):
            if orange:
                color = linear(ORANGE)
            else:
                shade = nodes.add("ShaderNodeAttribute", out=2, attribute_name="tint")
                froth = nodes.add("ShaderNodeAttribute", out=2, attribute_name="foam")
                ink = nodes.ramp(shade, [(i / 3, linear(c)) for i, c in enumerate(INK)])
                # By night the sea takes the colours of the icon's water.
                spot = nodes.add("ShaderNodeNewGeometry")
                height = nodes.add("ShaderNodeSeparateXYZ", {0: spot}, 2)
                height = nodes.math("DIVIDE", height, 53.0, clamp=True)
                lit = nodes.ramp(height, [(0.0, linear("#1c62bd")), (1.0, linear("#3cc3ff"))])
                dim = nodes.ramp(height, [(0.0, linear("#0b3a80")), (1.0, linear("#1479bd"))])
                ink = nodes.mix(self._knob(nodes, "night", 0.0), ink, nodes.mix(shade, dim, lit))
                # Straight from ink to white would pass through grey.
                pale = nodes.mix(nodes.math("MULTIPLY", froth, 2.2, clamp=True), ink, linear("#86b3d4"))
                color = nodes.mix(
                    nodes.math("MULTIPLY_ADD", froth, 1.8, -0.55, clamp=True), pale, linear(FOAM)
                )
            return nodes.add(
                "ShaderNodeBsdfPrincipled",
                {
                    "Base Color": color,
                    "Roughness": 0.32,
                    "Specular IOR Level": 0.5,
                    "Emission Color": color,
                    "Emission Strength": 0.12 if orange else 0.0,
                },
            )

        cloud.materials.append(self._material(name, glaze))
        self.clouds[name] = cloud
        return thing

    def place(self, name, x, v=None, foam=None, tint=None):
        """Move a cloud's balls. `v` is per frame, for the motion blur."""
        # Cycles takes velocities per second.
        v = None if v is None else np.asarray(v, "f") * self.scene.render.fps
        cloud = self.clouds[name]
        for key, kind, value in (
            ("position", "vector", x),
            ("velocity", "vector", v),
            ("foam", "value", foam),
            ("tint", "value", tint),
        ):
            if value is not None:
                data = np.ascontiguousarray(value, "f").ravel()
                cloud.attributes[key].data.foreach_set(kind, data)
        cloud.update_tag()

    def look(self, eye, target, lens=35, roll=0.0, focus=None, fstop=2.8):
        """Aim the camera. `lens` is in millimetres on a frame 24 mm high."""
        eye, target = Vector(eye), Vector(target)
        turn = (target - eye).to_track_quat("-Z", "Y")
        self.camera.location = eye
        self.camera.rotation_quaternion = turn @ Quaternion((0, 0, 1), roll)
        self.camera.data.lens = lens
        dof = self.camera.data.dof
        dof.use_dof = focus is not None
        if focus is not None:
            dof.focus_distance = focus if np.isscalar(focus) else (Vector(focus) - eye).length
            dof.aperture_fstop = fstop

    def pier(self, scale=1.0, depth=16.0):
        """The H of Hatoba's icon, standing on the floor. One unit is 5.6 of the icon's."""
        unit = scale / 5.6
        curve = bpy.data.curves.new("pier", "CURVE")
        curve.dimensions, curve.fill_mode = "2D", "BOTH"
        curve.extrude, curve.bevel_depth, curve.bevel_resolution = depth * scale / 2, 0.7 * scale, 6
        inset = 0.7 * scale / unit

        def outline(points):
            spline = curve.splines.new("POLY")
            spline.points.add(len(points) - 1)
            for point, (x, y) in zip(spline.points, points):
                point.co = ((x - 512) * unit, (960 - y) * unit, 0, 1)
            spline.use_cyclic_u = True

        def arch(left, right):
            middle, r = (left + right) / 2, (right - left) / 2 - inset
            turn = np.linspace(np.pi, 0, 48)
            top = 272 + (right - left) / 2
            return [(middle + r * np.cos(a), top - r * np.sin(a)) for a in turn]

        bar_top, bar_low = 500 + inset, 588 - inset
        outline(
            [(288 + inset, 960)]
            + arch(288, 392)
            + [(392 - inset, bar_top), (632 + inset, bar_top)]
            + arch(632, 736)
            + [(736 - inset, 960), (632 + inset, 960), (632 + inset, bar_low)]
            + [(392 - inset, bar_low), (392 - inset, 960)]
        )

        def porcelain(nodes):
            return nodes.add(
                "ShaderNodeBsdfPrincipled",
                {
                    "Base Color": linear("#e9edf5"),
                    "Roughness": 0.35,
                    "Specular IOR Level": 0.5,
                    "Emission Color": linear("#f6f8ff"),
                    "Emission Strength": nodes.math("MULTIPLY", self._knob(nodes, "night", 0.0), 0.7),
                },
            )

        curve.materials.append(self._material("porcelain", porcelain))
        thing = bpy.data.objects.new("pier", curve)
        thing.rotation_euler = (np.pi / 2, 0, 0)
        self.scene.collection.objects.link(thing)
        return thing

    def shoot(self, path):
        self.scene.render.filepath = str(path)
        bpy.ops.render.render(write_still=True)
