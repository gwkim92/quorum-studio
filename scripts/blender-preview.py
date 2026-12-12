"""Room-local Blender preview. Run before a background modeling script, or in a fresh viewer."""
import contextlib
import fcntl
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import traceback
import uuid

import bpy
from bpy.app.handlers import persistent
from mathutils import Vector

SCRIPT = Path(__file__).resolve()
ROOM = str(uuid.UUID(os.environ["QUORUM_BLENDER_ROOM"]))
CACHE = Path.home() / "Library" / "Caches" / "Quorum Studio" / "Blender" / ROOM
CACHE.mkdir(mode=0o700, parents=True, exist_ok=True)
SNAPSHOT = CACHE / "preview.blend"
LOCK = CACHE / "viewer.lock"
STATUS = CACHE / "viewer.json"


def try_lock():
    handle = LOCK.open("a")
    try:
        fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        return handle
    except BlockingIOError:
        handle.close()
        return None


def open_viewer():
    handle = try_lock()
    if handle is None:
        return
    handle.close()
    env = {k: os.environ[k] for k in ('HOME', 'USER', 'LANG', 'TMPDIR', 'PATH') if k in os.environ}
    env['QUORUM_BLENDER_ROOM'] = ROOM
    with (CACHE / "viewer.log").open("w") as log:
        subprocess.Popen([bpy.app.binary_path, "--factory-startup", "--disable-autoexec",
                          "--python", str(SCRIPT), "--", "quorum-viewer"],
                         cwd=CACHE, stdin=subprocess.DEVNULL, stdout=log, stderr=log,
                         start_new_session=True, close_fds=True, env=env)


@persistent
def publish(scene=None, *_):
    """Publish complete scenes only. A preview error must never abort the asset build."""
    if not isinstance(scene, bpy.types.Scene):
        scene = bpy.context.scene  # save_post passes the destination file path
    temp = CACHE / (uuid.uuid4().hex + ".blend")
    try:
        if not any(ob.type in {'MESH', 'CURVE', 'SURFACE', 'FONT', 'VOLUME', 'POINTCLOUD', 'CURVES'}
                   for ob in scene.objects):
            return
        bpy.data.libraries.write(str(temp), {scene}, path_remap='ABSOLUTE')
        os.replace(temp, SNAPSHOT)
        open_viewer()
    except Exception:
        traceback.print_exc()
    finally:
        with contextlib.suppress(OSError):
            temp.unlink()


def frame_model(scene, window):
    points = [ob.matrix_world @ Vector(corner) for ob in scene.objects
              if ob.type in {'MESH', 'CURVE', 'SURFACE', 'FONT', 'VOLUME', 'POINTCLOUD', 'CURVES'}
              and not ob.hide_viewport for corner in ob.bound_box]
    if not points:
        return
    lo = Vector(min(v[i] for v in points) for i in range(3))
    hi = Vector(max(v[i] for v in points) for i in range(3))
    direction = Vector((-.32, 1, -.08))
    for area in window.screen.areas:
        if area.type != 'VIEW_3D':
            continue
        space = area.spaces.active
        space.overlay.show_overlays = False
        space.shading.type = 'MATERIAL'
        space.shading.use_scene_world = False
        space.shading.use_scene_lights = False
        view = space.region_3d
        view.view_rotation = direction.to_track_quat('-Z', 'Y')
        view.view_perspective = 'ORTHO'
        view.view_location = (lo + hi) / 2
        view.view_distance = max(.01, (hi - lo).length * 1.18)
        area.tag_redraw()


def view():
    lock = try_lock()
    if not lock:
        bpy.ops.wm.quit_blender()
        return
    window = bpy.context.window_manager.windows[0]
    current = window.scene
    last = None
    owned = set()

    def tick():
        nonlocal current, last, owned
        if lock.closed or bpy.data.filepath or window.scene != current:
            lock.close()
            return None
        if bpy.context.mode != 'OBJECT' or bpy.app.is_job_running('RENDER'):
            return .75
        try:
            stamp = SNAPSHOT.stat()
            revision = (stamp.st_ino, stamp.st_mtime_ns)
            if revision == last:
                return .75
            before = set(bpy.data.user_map())
            with bpy.data.libraries.load(str(SNAPSHOT), link=False) as (src, dst):
                dst.scenes = src.scenes[:1]
            fresh = dst.scenes[0]
            if not fresh:
                raise ValueError("Missing scene")
            added = set(bpy.data.user_map()) - before
            fresh.name = "Quorum · " + time.strftime("%H:%M:%S", time.localtime(stamp.st_mtime))
            window.scene = fresh
            window.view_layer.update()
            first = last is None
            previous = owned
            owned, current, last = added, fresh, revision
            if first:
                frame_model(fresh, window)
            if previous:
                bpy.data.batch_remove(ids=previous)
            data = dict(pid=os.getpid(), updated=stamp.st_mtime, scene=fresh.name,
                        objects=len(fresh.objects), meshes=sum(o.type == 'MESH' for o in fresh.objects))
            STATUS.write_text(json.dumps(data), encoding="utf8")
        except Exception:
            traceback.print_exc()
        return .75

    bpy.app.timers.register(tick, first_interval=.5)


if bpy.app.background:
    bpy.quorum_preview = publish
    bpy.app.handlers.render_init.append(publish)
    bpy.app.handlers.save_post.append(publish)
elif __name__ == '__main__' and sys.argv[-1] == 'quorum-viewer':
    view()
