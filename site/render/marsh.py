"""The marsh: the 3D scenes behind browser.yashnas.xyz, built and rendered from this one file (no assets, no add-ons).

    blender -b --factory-startup -P site/render/marsh.py -- --shot 1 --out frames/1

Every profile is a sealed glass lantern with its own flame; the robot is their keeper. Shots: idle, 1 to 6 (see SHOTS).
Options: --start N --end N (frames, both included), --samples N, --width N, --height N, --frames N (the shot's length),
--device auto|optix|cuda|metal|cpu. Frames are WebP, named 0000.webp and up; one that exists already is skipped.
Everything is a function of the frame number, so any frame can be rendered alone and in any order.
"""
import argparse
import math
import os
import random
import sys

import bpy
from mathutils import Matrix, Vector

TAU = math.tau
AMBER, CORAL, MINT, SKY, GOLD = (1, .42, .08), (1, .16, .07), (.18, 1, .45), (.16, .62, 1), (1, .72, .25)
FLAMES = [AMBER, MINT, CORAL, SKY, GOLD]


# ---- small helpers ----

def mix(a, b, t):
    return tuple(x + (y - x) * t for x, y in zip(a, b)) if isinstance(a, (tuple, list, Vector)) else a + (b - a) * t


def ramp(t, a, b):
    """0 before a, 1 after b, eased between."""
    t = max(0.0, min(1.0, (t - a) / (b - a)))
    return t * t * (3 - 2 * t)


def link(ob, parent=None):
    bpy.context.scene.collection.objects.link(ob)
    if parent:
        ob.parent = parent
    return ob


def empty(name, loc=(0, 0, 0), parent=None):
    ob = link(bpy.data.objects.new(name, None), parent)
    ob.location = loc
    return ob


def mesh(name, verts, faces, mats, parent=None, loc=(0, 0, 0), smooth=True, ids=None):
    me = bpy.data.meshes.new(name)
    me.from_pydata(verts, [], faces)
    for m in mats if isinstance(mats, (list, tuple)) else [mats]:
        me.materials.append(m)
    for i, p in enumerate(me.polygons):
        p.use_smooth = smooth
        if ids:
            p.material_index = ids[i]
    me.update()
    ob = link(bpy.data.objects.new(name, me), parent)
    ob.location = loc
    return ob


def lathe_data(profile, seg=40):
    """Verts and faces of (radius, height) pairs turned round the z axis."""
    verts, faces = [], []
    for r, z in profile:
        for i in range(seg):
            a = TAU * i / seg
            verts.append((r * math.cos(a), r * math.sin(a), z))
    for j in range(len(profile) - 1):
        for i in range(seg):
            k = (i + 1) % seg
            faces.append((j * seg + i, j * seg + k, (j + 1) * seg + k, (j + 1) * seg + i))
    return verts, faces


def lathe(name, profile, mat, parent=None, loc=(0, 0, 0), seg=40):
    v, f = lathe_data(profile, seg)
    return mesh(name, v, f, mat, parent, loc)


def rbox(name, size, bevel, mat, parent=None, loc=(0, 0, 0)):
    x, y, z = (s / 2 for s in size)
    v = [(sx * x, sy * y, sz * z) for sx in (-1, 1) for sy in (-1, 1) for sz in (-1, 1)]
    f = [(0, 1, 3, 2), (4, 6, 7, 5), (0, 4, 5, 1), (2, 3, 7, 6), (0, 2, 6, 4), (1, 5, 7, 3)]
    ob = mesh(name, v, f, mat, parent, loc)
    if bevel:
        b = ob.modifiers.new("bevel", "BEVEL")
        b.width, b.segments, b.limit_method = bevel, 8, "NONE"
    return ob


def ball(name, radii, mat, parent=None, loc=(0, 0, 0), seg=32):
    prof = [(math.sin(math.pi * i / 16), -math.cos(math.pi * i / 16)) for i in range(17)]
    ob = lathe(name, prof, mat, parent, loc, seg)
    ob.scale = radii
    return ob


def tube(name, pts, r, mat, parent=None, cyclic=False):
    cu = bpy.data.curves.new(name, "CURVE")
    cu.dimensions, cu.bevel_depth, cu.bevel_resolution, cu.use_fill_caps = "3D", r, 4, True
    sp = cu.splines.new("POLY")
    sp.points.add(len(pts) - 1)
    for p, q in zip(sp.points, pts):
        p.co = (*q, 1)
    sp.use_cyclic_u, sp.use_smooth = cyclic, True
    cu.materials.append(mat)
    return link(bpy.data.objects.new(name, cu), parent)


def ring(r, z=0, n=32, axis="z"):
    pts = [(r * math.cos(TAU * i / n), r * math.sin(TAU * i / n)) for i in range(n)]
    return [(a, b, z) if axis == "z" else (a, 0, b + z) for a, b in pts]


# ---- materials: every one fades into the same fog, which costs no noise the way a real volume would ----

class Air:
    """The fog and the sky, set per frame."""

    def __init__(self):
        g = bpy.data.node_groups.new("Fog", "ShaderNodeTree")
        g.interface.new_socket("Shader", in_out="INPUT", socket_type="NodeSocketShader")
        g.interface.new_socket("Shader", in_out="OUTPUT", socket_type="NodeSocketShader")
        n, l = g.nodes, g.links
        gi, go = n.new("NodeGroupInput"), n.new("NodeGroupOutput")
        cam, path = n.new("ShaderNodeCameraData"), n.new("ShaderNodeLightPath")
        self.density = n.new("ShaderNodeMath"); self.density.operation = "MULTIPLY"
        power = n.new("ShaderNodeMath"); power.operation = "EXPONENT"
        inv = n.new("ShaderNodeMath"); inv.operation = "SUBTRACT"; inv.inputs[0].default_value = 1
        seen = n.new("ShaderNodeMath"); seen.operation = "SUBTRACT"; seen.inputs[0].default_value = 1
        fac = n.new("ShaderNodeMath"); fac.operation = "MULTIPLY"
        self.emit, m = n.new("ShaderNodeEmission"), n.new("ShaderNodeMixShader")
        l.new(cam.outputs["View Distance"], self.density.inputs[0])
        l.new(self.density.outputs[0], power.inputs[0]); l.new(power.outputs[0], inv.inputs[1])
        l.new(path.outputs["Is Diffuse Ray"], seen.inputs[1])
        l.new(inv.outputs[0], fac.inputs[0]); l.new(seen.outputs[0], fac.inputs[1])
        l.new(fac.outputs[0], m.inputs[0]); l.new(gi.outputs[0], m.inputs[1]); l.new(self.emit.outputs[0], m.inputs[2])
        l.new(m.outputs[0], go.inputs[0])
        self.group = g

        w = bpy.data.worlds.new("Sky"); bpy.context.scene.world = w
        w.use_nodes = True
        n, l = w.node_tree.nodes, w.node_tree.links
        n.clear()
        geo, sep = n.new("ShaderNodeTexCoord"), n.new("ShaderNodeSeparateXYZ")
        self.sky, bg, out = n.new("ShaderNodeValToRGB"), n.new("ShaderNodeBackground"), n.new("ShaderNodeOutputWorld")
        self.sky.color_ramp.interpolation = "EASE"
        self.sky.color_ramp.elements.new(.22)
        l.new(geo.outputs["Generated"], sep.inputs[0]); l.new(sep.outputs["Z"], self.sky.inputs[0])
        l.new(self.sky.outputs[0], bg.inputs[0]); l.new(bg.outputs[0], out.inputs[0])

        self.sun = link(bpy.data.objects.new("sun", bpy.data.lights.new("sun", "SUN")))
        self.sun.data.angle = .12

    #       horizon             middle              top                 fog     sun colour       sun  height
    TIMES = [((.125, .205, .185), (.024, .076, .086), (.007, .026, .036), .024, (.55, .85, .95), .5, 38),    # dusk
             ((.034, .078, .080), (.009, .029, .036), (.003, .011, .016), .024, (.45, .75, .95), .3, 55),     # night
             ((1.0, .66, .38), (.60, .66, .58), (.24, .43, .47), .020, (1, .66, .36), 3.4, 16)]              # dawn

    def at(self, time):
        i = min(int(time), 1)
        h, m, z, d, sc, se, up = (mix(a, b, time - i) for a, b in zip(self.TIMES[i], self.TIMES[i + 1]))
        for el, c in zip(self.sky.color_ramp.elements, (h, m, z)):
            el.color = (*c, 1)
        self.emit.inputs["Color"].default_value = (*h, 1)
        self.density.inputs[1].default_value = -d
        self.sun.data.color, self.sun.data.energy = sc, se
        self.sun.rotation_euler = (math.radians(90 - up), 0, math.radians(-38))


class Kit:
    """The materials."""

    def __init__(self, air):
        self.air = air
        self.brass = self.make("brass", (.62, .36, .13), metallic=1, rough=.28)
        self.iron = self.make("iron", (.035, .045, .045), metallic=.7, rough=.45)
        self.enamel = self.make("enamel", (.78, .74, .64), rough=.22, coat=.6)
        self.orange = self.make("orange", (.86, .27, .04), rough=.3, coat=.5)
        self.black = self.make("visor", (.004, .007, .008), rough=.06, coat=1)
        self.wood = self.make("wood", (.16, .085, .045), rough=.6, grain=(.05, .025, .013))
        self.hull = self.make("hull", (.02, .13, .13), rough=.35, coat=.4, grain=(.012, .075, .08))
        self.reed = self.make("reed", (.055, .10, .045), rough=.7)
        self.glass = self.make_glass()
        self.water = self.make_water()
        self.flame = self.make_glow("flame", 8.5)
        self.halo = self.make_halo()
        self.eye = self.make_glow("eye", 4.5)

    def finish(self, m, shader):
        nt = m.node_tree
        fog, out = nt.nodes.new("ShaderNodeGroup"), nt.nodes.new("ShaderNodeOutputMaterial")
        fog.node_tree = self.air.group
        nt.links.new(shader, fog.inputs[0]); nt.links.new(fog.outputs[0], out.inputs[0])
        return m

    def blank(self, name):
        m = bpy.data.materials.new(name)
        m.use_nodes = True
        m.node_tree.nodes.clear()
        return m, m.node_tree.nodes, m.node_tree.links

    def make(self, name, colour, metallic=0, rough=.5, coat=0, grain=None):
        m, n, l = self.blank(name)
        p = n.new("ShaderNodeBsdfPrincipled")
        p.inputs["Base Color"].default_value = (*colour, 1)
        p.inputs["Metallic"].default_value, p.inputs["Roughness"].default_value = metallic, rough
        p.inputs["Coat Weight"].default_value = coat
        if grain:
            tc, mp, no, rp = (n.new(k) for k in ("ShaderNodeTexCoord", "ShaderNodeMapping", "ShaderNodeTexNoise", "ShaderNodeValToRGB"))
            mp.inputs["Scale"].default_value = (22, 2.2, 22)
            no.inputs["Detail"].default_value = 6
            rp.color_ramp.elements[0].color, rp.color_ramp.elements[1].color = (*grain, 1), (*colour, 1)
            rp.color_ramp.elements[0].position, rp.color_ramp.elements[1].position = .35, .65
            l.new(tc.outputs["Object"], mp.inputs[0]); l.new(mp.outputs[0], no.inputs["Vector"])
            l.new(no.outputs[0], rp.inputs[0]); l.new(rp.outputs[0], p.inputs["Base Color"])
        return self.finish(m, p.outputs[0])

    def make_glass(self):
        # Clear to everything but a direct look, so the flame's light gets out without caustic noise.
        m, n, l = self.blank("glass")
        g, t, x, path, near = (n.new(k) for k in ("ShaderNodeBsdfGlossy", "ShaderNodeBsdfTransparent", "ShaderNodeMixShader", "ShaderNodeLightPath", "ShaderNodeFresnel"))
        g.inputs["Roughness"].default_value = .02
        t.inputs["Color"].default_value = (.93, .97, .95, 1)
        near.inputs["IOR"].default_value = 1.45
        k = n.new("ShaderNodeMath"); k.operation = "MULTIPLY"
        l.new(near.outputs[0], k.inputs[0]); l.new(path.outputs["Is Camera Ray"], k.inputs[1])
        l.new(k.outputs[0], x.inputs[0]); l.new(t.outputs[0], x.inputs[1]); l.new(g.outputs[0], x.inputs[2])
        return self.finish(m, x.outputs[0])

    def make_water(self):
        m, n, l = self.blank("water")
        p, geo, no, b = (n.new(k) for k in ("ShaderNodeBsdfPrincipled", "ShaderNodeNewGeometry", "ShaderNodeTexNoise", "ShaderNodeBump"))
        p.inputs["Base Color"].default_value = (.004, .017, .018, 1)
        p.inputs["Roughness"].default_value, p.inputs["IOR"].default_value = .045, 1.6
        no.noise_dimensions = "4D"
        no.inputs["Scale"].default_value, no.inputs["Detail"].default_value = 1.7, 3
        b.inputs["Strength"].default_value, b.inputs["Distance"].default_value = .16, .1
        l.new(geo.outputs["Position"], no.inputs["Vector"]); l.new(no.outputs[0], b.inputs["Height"]); l.new(b.outputs[0], p.inputs["Normal"])
        self.waves = no.inputs["W"]
        return self.finish(m, p.outputs[0])

    def make_glow(self, name, strength):
        """Colour and brightness come from the object (its colour and alpha), so all flames share one material."""
        m, n, l = self.blank(name)
        info, e, k, lw, white = (n.new(x) for x in ("ShaderNodeObjectInfo", "ShaderNodeEmission", "ShaderNodeMath", "ShaderNodeLayerWeight", "ShaderNodeMix"))
        k.operation, k.inputs[1].default_value = "MULTIPLY", strength
        white.data_type = "RGBA"
        white.inputs["B"].default_value = (1, .93, .78, 1)
        inv = n.new("ShaderNodeMath"); inv.operation = "MULTIPLY_ADD"; inv.inputs[1].default_value, inv.inputs[2].default_value = -.9, .42
        lw.inputs["Blend"].default_value = .45
        l.new(lw.outputs["Facing"], inv.inputs[0]); l.new(inv.outputs[0], white.inputs["Factor"])
        l.new(info.outputs["Color"], white.inputs["A"]); l.new(white.outputs["Result"], e.inputs["Color"])
        l.new(info.outputs["Alpha"], k.inputs[0]); l.new(k.outputs[0], e.inputs["Strength"])
        return self.finish(m, e.outputs[0])


    def make_halo(self):
        """The soft glow round a flame: a card that faces the camera and fades to nothing at its edge."""
        m, n, l = self.blank("halo")
        info, tc, ln, inv, pw, k, e, t, add = (n.new(x) for x in ("ShaderNodeObjectInfo", "ShaderNodeTexCoord", "ShaderNodeVectorMath", "ShaderNodeMath", "ShaderNodeMath",
                                                                  "ShaderNodeMath", "ShaderNodeEmission", "ShaderNodeBsdfTransparent", "ShaderNodeAddShader"))
        ln.operation, inv.operation, pw.operation, k.operation = "LENGTH", "SUBTRACT", "POWER", "MULTIPLY"
        inv.inputs[0].default_value, inv.use_clamp, pw.inputs[1].default_value = 1, True, 3.2
        l.new(tc.outputs["Object"], ln.inputs[0]); l.new(ln.outputs["Value"], inv.inputs[1]); l.new(inv.outputs[0], pw.inputs[0])
        l.new(pw.outputs[0], k.inputs[0]); l.new(info.outputs["Alpha"], k.inputs[1])
        l.new(info.outputs["Color"], e.inputs["Color"]); l.new(k.outputs[0], e.inputs["Strength"])
        l.new(t.outputs[0], add.inputs[0]); l.new(e.outputs[0], add.inputs[1])
        out = n.new("ShaderNodeOutputMaterial"); l.new(add.outputs[0], out.inputs[0])
        return m


# ---- things ----

class Halo:
    all, card = [], None

    def __init__(self, kit, size):
        if Halo.card is None:
            ob = mesh("halo", [(-1, -1, 0), (1, -1, 0), (1, 1, 0), (-1, 1, 0)], [(0, 1, 2, 3)], kit.halo)
            Halo.card = ob.data; bpy.data.objects.remove(ob)
        self.ob, self.size = link(bpy.data.objects.new("halo", Halo.card)), size
        for ray in ("diffuse", "transmission", "volume_scatter", "shadow"):
            setattr(self.ob, "visible_" + ray, False)
        Halo.all.append(self)

    def put(self, at, colour, power):
        self.ob.location, self.ob.color = at, (*colour, .55 * power)
        self.ob.scale = (self.size * (.4 + .6 * min(power, 1)),) * 3

    @staticmethod
    def face(cam):
        # Part of the way to the camera and smaller by as much, so it looks the same but the water never cuts through it.
        for h in Halo.all:
            to = cam.location - h.ob.location
            h.ob.location += to * .4
            h.ob.scale *= .6
            h.ob.rotation_euler = (-to).to_track_quat("-Z", "Y").to_euler()

class Lantern:
    """Origin at the ring it hangs by; about 0.5 m tall. `lit` 1 is awake, .06 an ember."""
    shell = flame_mesh = None

    def __init__(self, kit, loc, colour=AMBER, light=True, scale=1.0, parent=None):
        if Lantern.shell is None:
            parts = [([(0, -.50), (.135, -.50), (.15, -.485), (.15, -.455), (.125, -.44), (0, -.44)], 0),            # base
                     ([(.118, -.44), (.128, -.38), (.128, -.22), (.112, -.165)], 1),                                   # glass
                     ([(0, -.165), (.125, -.165), (.138, -.15), (.125, -.13), (.07, -.075), (.045, -.05), (.03, -.03), (0, -.03)], 0)]  # cap
            v, f, ids = [], [], []
            for prof, m in parts:
                a, b = lathe_data(prof, 40)
                f += [tuple(i + len(v) for i in q) for q in b]; v += a; ids += [m] * len(b)
            ob = mesh("lantern", v, f, [kit.brass, kit.glass], ids=ids)
            Lantern.shell = ob.data; bpy.data.objects.remove(ob)
            prof = [(0, 0), (.020, .008), (.034, .03), (.036, .05), (.028, .08), (.016, .115), (.007, .145), (0, .165)]
            ob = lathe("flame", prof, kit.flame, seg=20)
            Lantern.flame_mesh = ob.data; bpy.data.objects.remove(ob)
            Lantern.rods = [tube("rod", [(x, y, -.45), (x, y, -.155)], .006, kit.brass).data for x, y in ((.136, 0), (0, .136), (-.136, 0), (0, -.136))]
            Lantern.rods.append(tube("bail", ring(.045, 0, axis="x"), .006, kit.brass, cyclic=True).data)
            for ob in [o for o in bpy.data.objects if o.name.startswith(("rod", "bail"))]:
                bpy.data.objects.remove(ob)
        self.root = empty("lamp", loc, parent)
        self.root.scale = (scale,) * 3
        link(bpy.data.objects.new("shell", Lantern.shell), self.root)
        for r in Lantern.rods:
            link(bpy.data.objects.new("rod", r), self.root)
        self.flame = link(bpy.data.objects.new("flame", Lantern.flame_mesh), self.root)
        self.flame.location = (0, 0, -.43)
        self.colour, self.seed, self.light = colour, random.random() * 99, None
        if light:
            self.light = link(bpy.data.objects.new("glow", bpy.data.lights.new("glow", "POINT")), self.root)
            self.light.location = (0, 0, -.34)
            self.light.data.shadow_soft_size = .035
            self.light.data.color = mix(colour, (1, .8, .55), .25)
        self.halo = Halo(kit, .55 * scale)

    def burn(self, now, lit=1.0):
        s = self.seed
        lick = 1 + .07 * math.sin(now * 3.1 + s) + .04 * math.sin(now * 7.3 + s * 2)
        size = .35 + .65 * lit
        self.flame.scale = (size * (1.06 - .06 * lick), size * (1.06 - .06 * lick), size * lick)
        self.flame.rotation_euler = (.06 * math.sin(now * 2.3 + s), .06 * math.cos(now * 1.9 + s), 0)
        self.flame.color = (*mix((.55, .10, .03), self.colour, ramp(lit, 0, .6)), max(lit, .0) ** 1.4 * .9 + .015)
        if self.light:
            self.light.data.energy = 11 * lit ** 1.4 * lick * self.root.scale[0] ** 2
        self.halo.put(self.root.location + Vector((0, 0, -.36 * self.root.scale[0])), self.colour, lit ** 1.4 * lick)


class Robot:
    """The keeper. Stands at its origin facing -y; about 1.2 m tall."""

    def __init__(self, kit, parent=None, loc=(0, 0, 0)):
        self.root = r = empty("robot", loc, parent)
        self.kit = kit
        lathe("body", [(0, 0), (.17, .0), (.225, .04), (.262, .16), (.262, .28), (.235, .42), (.18, .52), (.11, .57), (0, .58)], kit.enamel, r, seg=56)
        tube("belt", ring(.268, .155, 56), .014, kit.orange, r, True)
        lathe("collar", [(.10, .56), (.125, .575), (.125, .60), (.09, .615)], kit.orange, r)
        ball("badge", (.042, .018, .042), kit.brass, r, (0, -.262, .33))
        self.head = h = empty("head", (0, 0, .62), r)
        rbox("skull", (.50, .40, .37), .16, kit.enamel, h, (0, 0, .19))
        rbox("visor", (.39, .10, .235), .048, kit.black, h, (0, -.175, .185))
        self.eyes = [ball("eye", (.032, .012, .046), kit.eye, h, (x, -.226, .19)) for x in (-.085, .085)]
        for x in (-1, 1):
            ear = lathe("ear", [(0, 0), (.075, 0), (.085, .015), (.085, .035), (.06, .055), (0, .055)], kit.orange, h, (x * .235, 0, .19))
            ear.rotation_euler = (0, x * math.pi / 2, 0)
        tube("stem", [(0, 0, .36), (0, .01, .42), (0, .03, .48)], .009, kit.brass, h)
        self.wisp = link(bpy.data.objects.new("wisp", Lantern.flame_mesh), h)
        self.wisp.location, self.wisp.scale = (0, .03, .48), (.8, .8, .8)
        self.halo = Halo(kit, .26)
        self.arms = [self.arm(kit, x) for x in (-1, 1)]

    def arm(self, kit, x):
        shoulder = empty("shoulder", (x * .235, 0, .46), self.root)
        ball("joint", (.062,) * 3, kit.orange, shoulder)
        lathe("upper", [(0, 0), (.036, -.01), (.040, -.10), (.036, -.21), (0, -.22)], kit.enamel, shoulder, seg=24)
        elbow = empty("elbow", (0, 0, -.225), shoulder)
        ball("joint", (.046,) * 3, kit.orange, elbow)
        lathe("fore", [(0, 0), (.032, -.01), (.045, -.12), (.050, -.185), (.03, -.20), (0, -.20)], kit.enamel, elbow, seg=24)
        hand = empty("hand", (0, 0, -.225), elbow)
        ball("palm", (.048, .040, .045), kit.orange, hand)
        for a in (-.5, .5, math.pi):
            tube("finger", [(.03 * math.sin(a), .03 * math.cos(a), -.02), (.05 * math.sin(a), .05 * math.cos(a), -.055), (.03 * math.sin(a), .03 * math.cos(a), -.09)], .012, kit.orange, hand)
        return shoulder, elbow, hand

    def pose(self, now, look=(0, 0), left=(0, 0, 0), right=(0, 0, 0), blink=0.0, eyes=AMBER):
        """Arms: (out sideways, forward, elbow bend) in degrees. look: (turn, nod)."""
        self.head.rotation_euler = (math.radians(look[1]), math.radians(1.5) * math.sin(now * .9), math.radians(look[0]))
        for x, (sh, el, _), (out, fwd, bend) in ((-1, self.arms[0], left), (1, self.arms[1], right)):
            sh.rotation_euler = (math.radians(-fwd), math.radians(-x * out), 0)
            el.rotation_euler = (math.radians(-bend * .35), math.radians(-x * bend), 0)
        for e in self.eyes:
            e.scale = (.032, .012, .046 * (1 - .92 * blink))
            e.color = (*mix(eyes, (1, .8, .5), .2), 1)
        lick = 1 + .12 * math.sin(now * 4.1) + .06 * math.sin(now * 9.7)
        self.wisp.scale = (.8, .8, .8 * lick)
        self.wisp.color = (*GOLD, .8)
        bpy.context.view_layer.update()
        self.halo.put(self.wisp.matrix_world @ Vector((0, 0, .06)), GOLD, .55 * lick)

    def hand(self, right=True):
        bpy.context.view_layer.update()
        return self.arms[1 if right else 0][2].matrix_world @ Vector((0, 0, -.07))


def boat(kit, parent=None, loc=(0, 0, 0)):
    root = empty("boat", loc, parent)
    nu, nv, v, f = 40, 14, [], []
    for i in range(nu + 1):
        u = 2 * i / nu - 1
        w = .46 * (1 - abs(u) ** 2.6) ** .8 + .012
        deep, rise = .27 * (1 - abs(u) ** 4) + .02, .20 * abs(u) ** 2.4
        for j in range(nv + 1):
            a = math.pi * j / nv
            v.append((1.35 * u, -w * math.cos(a), .20 + rise - deep * math.sin(a) ** .7))
    for i in range(nu):
        for j in range(nv):
            a = i * (nv + 1) + j
            f.append((a, a + 1, a + nv + 2, a + nv + 1))
    hull = mesh("hull", v, f, kit.hull, root)
    s = hull.modifiers.new("skin", "SOLIDIFY"); s.thickness = .035
    for side in (0, nv):
        tube("rail", [v[i * (nv + 1) + side] for i in range(nu + 1)], .021, kit.wood, root)
    for x in (-.72, .72):
        rbox("seat", (.20, .74, .03), .008, kit.wood, root, (x, 0, .17))
    rbox("floor", (1.5, .5, .02), .005, kit.wood, root, (0, 0, .0))
    return root


def post(kit, loc, height=1.7, arm=.42, turn=0.0):
    """A pole with an arm; returns where a lantern hangs, in the world."""
    root = empty("post", loc)
    root.rotation_euler = (0, 0, turn)
    lathe("pole", [(0, -1.5), (.055, -1.5), (.05, height * .6), (.042, height), (0, height + .015)], kit.wood, root, seg=14)
    rbox("arm", (arm + .1, .05, .05), .01, kit.wood, root, (arm / 2 - .02, 0, height - .12))
    tube("brace", [(.03, 0, height - .42), (arm * .62, 0, height - .15)], .016, kit.wood, root)
    tube("hook", [(arm - .03, 0, height - .14), (arm - .03, 0, height - .20)], .007, kit.iron, root)
    return Matrix.Translation(loc) @ Matrix.Rotation(turn, 4, "Z") @ Vector((arm - .03, 0, height - .245))


def reeds(kit, spots, seed=3):
    rnd, kinds = random.Random(seed), []
    for _ in range(4):
        v, f = [], []
        for _ in range(34):
            x, y, h = rnd.gauss(0, .22), rnd.gauss(0, .22), rnd.uniform(.5, 1.5)
            a, lean, w = rnd.uniform(0, TAU), rnd.uniform(.05, .5), rnd.uniform(.006, .013)
            b = len(v)
            for k in range(6):
                t = k / 5
                px, py = x + math.cos(a) * lean * t * t * h, y + math.sin(a) * lean * t * t * h
                ww = w * (1 - t * .9)
                v += [(px - math.sin(a) * ww, py + math.cos(a) * ww, h * t - .1), (px + math.sin(a) * ww, py - math.cos(a) * ww, h * t - .1)]
                if k:
                    f.append((b + 2 * k - 2, b + 2 * k - 1, b + 2 * k + 1, b + 2 * k))
        ob = mesh("reed", v, f, kit.reed)
        kinds.append(ob.data); bpy.data.objects.remove(ob)
    for x, y, s in spots:
        ob = link(bpy.data.objects.new("reeds", rnd.choice(kinds)))
        ob.location, ob.rotation_euler, ob.scale = (x, y, 0), (0, 0, rnd.uniform(0, TAU)), (s, s, s * rnd.uniform(.8, 1.25))


def banks(kit, box, count, keep=lambda x, y: True, seed=5):
    rnd, out = random.Random(seed), []
    while len(out) < count:
        x, y = rnd.uniform(box[0], box[1]), rnd.uniform(box[2], box[3])
        if keep(x, y):
            out.append((x, y, rnd.uniform(.7, 1.3)))
    reeds(kit, out, seed)


class Stage:
    """`tall`: a portrait picture for phones, which keeps the subject in the middle instead of leaving room for text beside it."""

    def __init__(self, tall):
        self.tall = tall
        for ob in list(bpy.data.objects):
            bpy.data.objects.remove(ob)
        self.air = Air()
        self.kit = Kit(self.air)
        s = 160
        mesh("water", [(-s, -s, 0), (s, -s, 0), (s, s, 0), (-s, s, 0)], [(0, 1, 2, 3)], self.kit.water)
        cam = bpy.data.cameras.new("cam")
        cam.sensor_width = 36
        self.cam = link(bpy.data.objects.new("cam", cam))
        bpy.context.scene.camera = self.cam
        cam.dof.use_dof = True

    def key(self, at, target, power, colour=(.62, .88, .95), size=1.6):
        if not hasattr(self, "soft"):
            self.soft = link(bpy.data.objects.new("key", bpy.data.lights.new("key", "AREA")))
            self.soft.visible_glossy = False
        at, target = Vector(at), Vector(target)
        self.soft.location, self.soft.data.energy, self.soft.data.color, self.soft.data.size = at, power, colour, size
        self.soft.rotation_euler = (target - at).to_track_quat("-Z", "Y").to_euler()

    def look(self, at, target, lens=35, focus=None, fstop=1.0, roll=0.0):
        at, target = Vector(at), Vector(target)
        self.cam.location = at
        self.cam.rotation_euler = ((target - at).to_track_quat("-Z", "Y") @ Matrix.Rotation(roll, 4, "Z").to_quaternion()).to_euler()
        self.cam.data.lens = lens * (.80 if self.tall else 1)
        self.cam.data.dof.focus_distance = (Vector(focus if focus is not None else target) - at).length
        self.cam.data.dof.aperture_fstop = fstop

    def field(self, count, box, keep=lambda x, y: True, seed=11, lights=14):
        """Posts with lanterns scattered over `box`; the nearest `lights` of them light what is around them."""
        rnd, spots = random.Random(seed), []
        for _ in range(4000):
            if len(spots) >= count:
                break
            x, y = rnd.uniform(box[0], box[1]), rnd.uniform(box[2], box[3])
            if keep(x, y) and all((x - a) ** 2 + (y - b) ** 2 > 1.7 ** 2 for a, b in spots):
                spots.append((x, y))
        spots.sort(key=lambda p: p[1])
        out = []
        for i, (x, y) in enumerate(spots):
            hang = post(self.kit, (x, y, 0), rnd.uniform(1.2, 2.3), turn=rnd.uniform(0, TAU))
            out.append(Lantern(self.kit, hang, rnd.choice(FLAMES), light=i < lights))
        return out


# ---- the shots: each builds its set and returns pose(t, now); t runs 0 to 1, now is seconds ----

def keeper(stage):
    """The robot in its boat with a lantern in its hand: shots idle, 1, 5 and 6."""
    k = stage.kit
    b = boat(k)
    lamp = Lantern(k, (0, 0, 0), AMBER, scale=.92)
    bot = Robot(k, b, (0, 0, .02))
    return b, bot, lamp


def bob(b, now, x=0.0, y=0.0):
    b.location = (x, y, .012 * math.sin(now * 1.3))
    b.rotation_euler = (math.radians(1.3) * math.sin(now * 1.05), math.radians(.8) * math.sin(now * .8 + 1), 0)


def hero_set(stage):
    b, bot, lamp = keeper(stage)
    field = stage.field(74, (-19, 19, 2.6, 44), lambda x, y: abs(x) > 1.6 or y > 7, lights=16)
    banks(stage.kit, (-17, 17, 1.8, 26), 120, lambda x, y: abs(x) > 2.3 + y * .1)
    reeds(stage.kit, [(-2.5, -.6, .8), (2.75, .15, 1), (3.1, -.7, .9), (-3.0, .5, 1.1)])
    return b, bot, lamp, field


def hero_pose(stage, parts, t, now, wave):
    b, bot, lamp, field = parts
    stage.air.at(.10 + .55 * t)
    stage.key((-2.2, -2.6, 2.4), (0, 0, .8), 34)
    bob(b, now)
    bot.pose(now, look=(-14 + 8 * t, -3), left=(18 + 112 * wave, 10, 20 + (28 + 24 * math.sin(now * 5.2)) * wave), right=(34, 104, 10),
             blink=1.0 if abs((now % 3.0) - 1.4) < .07 else 0.0)
    lamp.root.location = bot.hand(True)
    lamp.root.rotation_euler = (.05 * math.sin(now * 1.7), .05 * math.sin(now * 1.4), 0)
    lamp.burn(now)
    for l in field:
        l.burn(now)
    e = t * t * (3 - 2 * t)
    at = mix((-.62, -3.7, .98), (-2.6, -8.6, 3.5), e)
    target = mix((-.72, .2, .80), (-.7, 5.5, 1.0), e)
    if stage.tall:
        at, target = mix((.05, -3.7, 1.0), (-.6, -8.6, 3.5), e), mix((.12, .2, .62), (.1, 5.5, .9), e)
    stage.look(at, target, mix(38, 30, e), focus=(0, -.1, .9), fstop=mix(.42, 1.1, e))


def shot_idle(stage):
    parts = hero_set(stage)
    # Loops: every motion has a whole number of turns in the shot, so the last frame meets the first.
    return lambda t, now: hero_pose(stage, parts, 0, now, ramp(t, .12, .28) * (1 - ramp(t, .68, .86)))


def shot_1(stage):
    parts = hero_set(stage)
    return lambda t, now: hero_pose(stage, parts, t, now, 0)


def shot_2(stage):
    """A row of lanterns, one after the other: each login sealed in its own glass."""
    k, lamps = stage.kit, []
    for i, c in enumerate([AMBER, MINT, CORAL, SKY, GOLD, MINT, AMBER]):
        lamps.append(Lantern(k, post(k, (i * 1.25, .16 * (i % 2), 0), 1.62 + .1 * math.sin(i * 2.1), turn=-math.pi / 2), c))
    far = stage.field(46, (-9, 17, 3.5, 34), lights=8, seed=21)
    banks(k, (-9, 17, 1.4, 20), 90, seed=8)

    def pose(t, now):
        stage.air.at(.4 + .3 * t)
        for l in lamps + far:
            l.burn(now)
        x = mix(.15, 6.1, t)
        stage.look((x - .55, -2.05 - .35 * math.sin(math.pi * t), 1.16), (x + (.0 if stage.tall else -.35), .2, 1.12), 42, focus=(x, -.32, 1.2), fstop=.5)
    return pose


def shot_3(stage):
    """A lantern whose light may only leave through its own glass pipe. The pipe fails; the lantern goes dark, and nothing leaks."""
    k = stage.kit
    lamp = Lantern(k, post(k, (0, 0, 0), 1.75, turn=-math.pi / 2), AMBER, scale=1.15)
    end = Lantern(k, post(k, (-7.4, 7.5, 0), 2.2, turn=-math.pi / 3), AMBER, scale=1.3)
    a, z = Vector((0, -.39, 1.62)), Vector((-7.2, 7.1, 2.05))
    path = [a.lerp(z, i / 60) + Vector((0, 0, 1.15 * math.sin(math.pi * i / 60))) for i in range(61)]
    tube("pipe", path, .05, k.glass)
    for i in range(4, 60, 8):
        d = (path[i + 1] - path[i - 1]).normalized()
        c = lathe("clamp", [(.052, -.02), (.066, -.02), (.066, .02), (.052, .02)], k.brass, loc=path[i], seg=24)
        c.rotation_euler = d.to_track_quat("Z", "Y").to_euler()
    beads = [ball("bead", (.026,) * 3, k.flame, seg=12) for _ in range(15)]
    glow = [Halo(k, .16) for _ in beads]
    far = stage.field(34, (-16, 9, 6, 38), lambda x, y: (x + 7) ** 2 + (y - 7) ** 2 > 6, lights=8, seed=31)
    banks(k, (-14, 9, 2.4, 22), 80, lambda x, y: abs(x + y * .9) > 1.4, seed=12)

    def pose(t, now):
        stage.air.at(.75 + .2 * t)
        cut = ramp(t, .52, .60)
        for l in far:
            l.burn(now)
        lamp.burn(now, 1 - .955 * ramp(t, .56, .70))
        end.burn(now, 1 - .97 * ramp(t, .50, .58))
        for i, b in enumerate(beads):
            u = (i / len(beads) + min(t, .56) * 1.6) % 1
            p = u * 60
            j = min(int(p), 59)
            b.location = path[j].lerp(path[j + 1], p - j)
            # The pipe goes dark from the far end back to the lantern.
            alive = 1 - ramp(t, .50 + .10 * (1 - u), .56 + .10 * (1 - u))
            b.color = (*AMBER, .9 * alive + .001)
            b.scale = (.030 * (.35 + .65 * alive),) * 3
            glow[i].put(b.location, AMBER, .45 * alive)
        e = ramp(t, 0, 1)
        aim = .75 if stage.tall else 0
        stage.look(mix((1.9, -3.5, 1.75), (.95, -2.35, 1.62), e), mix((-1.35 + aim, 1.6, 1.62), (-.62 + aim * .6, .4, 1.5), e), mix(32, 40, e), focus=(0, -.3, 1.4), fstop=.7 + .2 * cut)
    return pose


def shot_4(stage):
    """More than two hundred lanterns afloat. All but a few go to sleep as embers; then one is woken."""
    k, lamps, rnd = stage.kit, [], random.Random(4)
    n, gap = 17, 1.05
    for i in range(n):
        for j in range(n):
            x, y = (i - n // 2) * gap + rnd.uniform(-.2, .2), (j - n // 2) * gap + rnd.uniform(-.2, .2)
            raft = lathe("raft", [(0, .015), (.2, .015), (.215, .03), (.2, .05), (0, .05)], k.wood, loc=(x, y, 0), seg=20)
            l = Lantern(k, (x, y, .55), rnd.choice(FLAMES), light=(i + j) % 2 == 0)
            l.x, l.y, l.raft, l.far = x, y, raft, math.hypot(x, y)
            l.keep = (i, j) in ((8, 8), (6, 11), (11, 6), (12, 11), (4, 5))
            l.wake = (i, j) == (9, 6)
            lamps.append(l)

    def pose(t, now):
        stage.air.at(1.0)
        for l in lamps:
            z = .012 * math.sin(now * 1.2 + l.seed)
            l.root.location.z, l.raft.location.z = .55 + z, z
            sleep = ramp(t, .20 + l.far * .035, .30 + l.far * .035)
            lit = 1.0 if l.keep else 1 - .95 * sleep
            if l.wake:
                lit = max(lit, 1.25 * ramp(t, .80, .90))
            l.burn(now, lit)
        e = ramp(t, 0, 1)
        stage.look(mix((0, -6.2, 1.9), (1.4, -8.0, 8.4), e), mix((0, 1.0, .1), (0, -.6, 0), e), mix(30, 33, e), focus=(0, 0, .2), fstop=2.2)
    return pose


def shot_5(stage):
    """A copy of the flame is shut in a brass capsule, crosses the water, and is lit again on the other side."""
    k = stage.kit
    b, bot, lamp = keeper(stage)
    friend = Lantern(k, post(k, (6.1, .55, 0), 1.45, turn=math.pi), AMBER)
    rbox("jetty", (2.6, 1.1, .07), .012, k.wood, loc=(7.5, .5, .30))
    for x in (6.35, 7.4, 8.5):
        for y in (.05, .95):
            lathe("leg", [(0, -1), (.05, -1), (.05, .36), (0, .37)], k.wood, loc=(x, y, 0), seg=12)
    cap = empty("capsule")
    raft = lathe("raft", [(0, .0), (.20, .0), (.22, .03), (.20, .06), (0, .06)], k.wood, cap, seg=28)
    lathe("cup", [(0, .06), (.10, .06), (.125, .09), (.13, .2), (.122, .2), (.118, .1), (.09, .075), (0, .075)], k.brass, cap)
    lid = lathe("lid", [(.13, 0), (.137, .02), (.13, .09), (.09, .145), (.03, .165), (.028, .19), (0, .195)], k.brass, cap)
    tube("seal", ring(.134, .2, 40), .008, k.orange, cap, True)
    copy = link(bpy.data.objects.new("copy", Lantern.flame_mesh))
    glow = link(bpy.data.objects.new("glow", bpy.data.lights.new("copyglow", "POINT")))
    shine = Halo(k, .42)
    glow.data.color, glow.data.shadow_soft_size = (1, .5, .18), .03
    far = stage.field(40, (-10, 17, 4, 34), lights=8, seed=41)
    banks(k, (-9, 16, 2.2, 20), 80, seed=17)
    reeds(k, [(8.6, 1.7, 1.1), (9.2, .4, 1), (5.2, 1.9, .9), (-1.9, 1.3, 1)])

    def pose(t, now):
        stage.air.at(1.0 + .25 * ramp(t, .6, 1))
        bob(b, now)
        stage.key((cap.location.x - 2, -2.8, 2.6), (cap.location.x, 0, .6), 30)
        shut, go, land, open_ = ramp(t, .20, .28), ramp(t, .30, .74), ramp(t, .74, .80), ramp(t, .80, .87)
        bot.pose(now, look=(42 - 10 * go, 10 - 8 * go), left=(16, 6, 14), right=(52, 98, 8), blink=1.0 if abs(t - .5) < .012 else 0)
        lamp.root.location = bot.hand(True)
        lamp.burn(now)
        x = mix(1.25, 5.35, go)
        cap.location = (x, -.42 + .30 * math.sin(math.pi * go) * -1 + .55 * land, .012 * math.sin(now * 1.4))
        cap.rotation_euler = (0, 0, go * 2.2)
        lifted = max(1 - shut, open_)
        lid.location = (0, 0, .2 + .34 * lifted)
        lid.rotation_euler = (math.radians(24) * lifted, 0, 0)
        home, there = lamp.root.location + Vector((0, 0, -.36)), friend.root.matrix_world.translation + Vector((0, 0, -.40))
        seat = cap.location + Vector((0, 0, .085))
        out, back = ramp(t, .03, .18), ramp(t, .87, .96)
        p = home.lerp(seat, out) + Vector((0, 0, .28 * math.sin(math.pi * out)))
        p = p.lerp(there, back) + Vector((0, 0, .30 * math.sin(math.pi * back)))
        copy.location = p
        copy.scale = (.75, .75, .75 * (1 + .08 * math.sin(now * 5)))
        seen = ramp(t, .02, .06) * (1 - ramp(t, .95, .98)) * (1 - .97 * shut * (1 - open_))
        copy.color = (*AMBER, .9 * seen + .001)
        glow.location, glow.data.energy = p + Vector((0, 0, .08)), 5 * seen
        shine.put(p + Vector((0, 0, .06)), AMBER, .8 * seen)
        friend.burn(now, .02 + .98 * ramp(t, .94, .99))
        for l in far:
            l.burn(now)
        cx = mix(.75, 5.2, ramp(t, .26, .80))
        mid = ramp(t, .28, .42) * (1 - ramp(t, .66, .80))
        cx = mix(cx, x, mid)  # keep pace with the capsule on its way over
        aim = mix(.05 if t < .5 else .2, .1, mid) if stage.tall else mix(.35, -.42, mid)
        stage.look((cx - .1, -3.35 + .75 * mid, 1.15 - .28 * mid), (cx + aim, .3, .72 - .24 * mid), 34, focus=(cx, -.3, .5), fstop=.8)
    return pose


def shot_6(stage):
    """Dawn. The keeper rows on, two lanterns stand at the jetty, and the marsh turns to light."""
    k = stage.kit
    b, bot, lamp = keeper(stage)
    pair = [Lantern(k, post(k, (x, 2.4, 0), 2.0, turn=t), c, scale=1.25) for x, t, c in ((-1.25 if stage.tall else -2.3, 0, SKY), (1.25 if stage.tall else 2.3, math.pi, MINT))]
    far = stage.field(52, (-20, 20, 7, 46), lambda x, y: abs(x) > 1.2 + y * .05, lights=8, seed=51)
    banks(k, (-18, 18, 3.5, 30), 130, lambda x, y: abs(x) > 2.6, seed=23)

    def pose(t, now):
        stage.air.at(1.25 + .75 * ramp(t, .05, .9))
        dim = 1 - .45 * ramp(t, .4, 1)
        stage.key((-2.4, -4.4, 2.8), (0, .5, .8), 40, (1, .84, .66))
        bob(b, now, 0, mix(-1.2, 1.6, ramp(t, 0, 1)))
        wave = ramp(t, .45, .6)
        bot.pose(now, look=(0, -4), left=(18 + 112 * wave, 10, 20 + (28 + 24 * math.sin(now * 5.2)) * wave), right=(34, 104, 10))
        lamp.root.location = bot.hand(True)
        lamp.burn(now, dim)
        for l in pair:
            l.burn(now, .3 + .7 * ramp(t, .3, .5))
        for l in far:
            l.burn(now, dim * .8)
        e = ramp(t, 0, 1)
        stage.look(mix((0, -6.4, 1.1), (0, -6.8, 2.1), e), mix((0, 1, .95), (0, 3, 2.75), e), mix(36, 28, e), focus=(0, 1.2, 1), fstop=1.4)
    return pose


SHOTS = {"idle": (shot_idle, 72), "1": (shot_1, 90), "2": (shot_2, 90), "3": (shot_3, 90), "4": (shot_4, 90), "5": (shot_5, 110), "6": (shot_6, 90)}
FPS = 24


def device(scene, want):
    prefs = bpy.context.preferences.addons["cycles"].preferences
    for kind in ([want.upper()] if want not in ("auto", "cpu") else ["OPTIX", "METAL", "CUDA"] if want == "auto" else []):
        try:
            prefs.compute_device_type = kind
        except TypeError:
            continue
        prefs.refresh_devices()
        got = [d for d in prefs.devices if d.type == kind]
        for d in prefs.devices:
            d.use = d.type == kind
        if got:
            scene.cycles.device = "GPU"
            return f"{kind}: {', '.join(d.name for d in got)}"
    scene.cycles.device = "CPU"
    return "CPU"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--shot", choices=list(SHOTS), required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--start", type=int, default=0)
    ap.add_argument("--end", type=int)
    ap.add_argument("--step", type=int, default=1)
    ap.add_argument("--frames", type=int)
    ap.add_argument("--samples", type=int, default=128)
    ap.add_argument("--width", type=int, default=1920)
    ap.add_argument("--height", type=int, default=1080)
    ap.add_argument("--device", default="auto")
    a = ap.parse_args(sys.argv[sys.argv.index("--") + 1:])

    random.seed(7)
    make, count = SHOTS[a.shot]
    count = a.frames or count
    stage = Stage(a.height > a.width)
    pose = make(stage)

    s = bpy.context.scene
    s.render.engine = "CYCLES"
    print("render device:", device(s, a.device), flush=True)
    c = s.cycles
    c.samples, c.use_adaptive_sampling, c.adaptive_threshold = a.samples, True, .02
    c.use_denoising, c.denoiser = True, "OPENIMAGEDENOISE"
    c.max_bounces, c.diffuse_bounces, c.glossy_bounces, c.transparent_max_bounces = 6, 2, 4, 12
    c.sample_clamp_indirect, c.caustics_reflective, c.caustics_refractive = 4, False, False
    s.render.use_persistent_data = True
    s.render.resolution_x, s.render.resolution_y, s.render.resolution_percentage = a.width, a.height, 100
    s.render.image_settings.file_format, s.render.image_settings.quality = "WEBP", 92
    s.view_settings.view_transform = "AgX"
    s.view_settings.look = "AgX - Medium High Contrast"
    s.view_settings.exposure = .35

    # A portrait frame keeps the height of the picture, so the subject stays as large as on a wide screen.
    stage.cam.data.sensor_fit = "VERTICAL"
    stage.cam.data.sensor_height = 36 * 9 / 16

    out = os.path.abspath(a.out)
    os.makedirs(out, exist_ok=True)
    for i in range(a.start, min(a.end if a.end is not None else count - 1, count - 1) + 1, a.step):
        path = os.path.join(out, f"{i:04d}.webp")
        if os.path.exists(path):
            continue
        t = i / count if a.shot == "idle" else i / (count - 1)
        now = i / FPS
        s.frame_set(i)
        stage.kit.waves.default_value = now * .22
        pose(t, now)
        Halo.face(stage.cam)
        s.render.filepath = path + ".part.webp"
        bpy.ops.render.render(write_still=True)
        os.replace(s.render.filepath, path)  # so a stopped render never leaves half a frame that would be skipped
        print(f"frame {i} of {count} done", flush=True)


main()
