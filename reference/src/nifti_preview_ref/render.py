"""Slice rendering: 2D extraction + grayscale windowing, label colouring, or
the colours of an RGB image."""

from __future__ import annotations

import math
from dataclasses import dataclass

import numpy as np

from . import labels as labels_mod
from .errors import PreviewError
from .orientation import ViewPlan
from .volume import NiftiVolume
from .windowing import apply_window

COLORMAPS = ("auto", "gray", "labels", "rgb")


@dataclass(frozen=True)
class RenderedSlice:
    view: str
    index: int
    width: int
    height: int
    colormap: str  # effective colormap: "gray", "labels" or "rgb"
    rgb: bytes  # height * width * 3 bytes, row-major, top row first

    def to_array(self) -> np.ndarray:
        return np.frombuffer(self.rgb, dtype=np.uint8).reshape(self.height, self.width, 3)


def effective_colormap(volume: NiftiVolume, colormap: str) -> str:
    """"auto" is "rgb" for RGB images, "labels" for label maps, "gray"
    otherwise; "rgb" is "gray" for an image that is not RGB."""
    if colormap not in COLORMAPS:
        raise ValueError(f"unknown colormap {colormap!r}")
    if colormap == "auto":
        if volume.is_rgb:
            return "rgb"
        return "labels" if volume.stats().labels.is_labels else "gray"
    if colormap == "rgb" and not volume.is_rgb:
        return "gray"
    return colormap


def colormap_choices(volume: NiftiVolume) -> list[str]:
    """The colormaps worth offering for this image, its default first."""
    if volume.is_rgb:
        return ["rgb", "gray"]
    return ["labels", "gray"] if volume.stats().labels.is_labels else ["gray"]


def render_slice(volume: NiftiVolume, plan: ViewPlan, index: int, colormap: str = "auto") -> RenderedSlice:
    volume.ensure_data()
    stats = volume.stats()
    cmap = effective_colormap(volume, colormap)
    if cmap == "rgb":
        rgb = volume.slice_rgb(plan, index)
    elif cmap == "labels":
        table = labels_mod.freesurfer_table() if stats.labels.scheme == "freesurfer" else None
        rgb = labels_mod.colorize(volume.slice_labels(plan, index), stats.labels.binary, table)
    else:
        gray = apply_window(volume.slice_values(plan, index), stats.window)
        rgb = np.repeat(gray[:, :, None], 3, axis=2)
    rgb = np.ascontiguousarray(rgb, dtype=np.uint8)
    return RenderedSlice(plan.view, index, rgb.shape[1], rgb.shape[0], cmap, rgb.tobytes())


def projected_slices(volume: NiftiVolume, plan: ViewPlan, index: int, slab_mm: float | None) -> range:
    """The slices of a view a maximum projection about slice ``index`` takes:
    all of them, or those of a slab at least ``slab_mm`` thick centred on it
    (an odd number, the slice itself at least)."""
    n = max(plan.n_slices, 1)
    if slab_mm is None:
        return range(0, n)
    a = plan.grid.affine if plan.grid is not None else volume.affine
    k = plan.slice_axis
    spacing = math.sqrt(sum(float(a[r][k]) ** 2 for r in range(3))) * volume.mm_per_unit()
    half = slab_mm / spacing if spacing > 0 else math.inf
    half = min(math.ceil((half - 1.0) / 2.0), n) if math.isfinite(half) and half > 1.0 else 0
    index = min(index, n - 1)
    return range(max(index - half, 0), min(index + half + 1, n))


def _finite(x) -> bool:
    return not (isinstance(x, float) and not math.isfinite(x))


def _label_max(best: np.ndarray, new: np.ndarray) -> np.ndarray:
    """Element by element, the larger label, a finite one before a NaN."""
    if best.dtype == object or new.dtype == object:
        pick = np.frompyfunc(lambda b, n: n if _finite(n) and (not _finite(b) or b < n) else b, 2, 1)
        return pick(best, new).astype(object)
    with np.errstate(invalid="ignore"):
        take = np.isfinite(new) & (~np.isfinite(best) | (best < new))
    return np.where(take, new, best)


def render_projection(volume: NiftiVolume, plan: ViewPlan, slices: range, colormap: str = "auto") -> RenderedSlice:
    """The maximum along the view's axis of its slices ``slices``, coloured
    as a slice is (the largest label of a label map); not for RGB images."""
    if len(slices) == 0 or slices.stop > plan.n_slices:
        raise PreviewError("bad_request", f"slices {slices.start}..{slices.stop} out of range 0..{plan.n_slices}")
    volume.ensure_data()
    stats = volume.stats()
    cmap = effective_colormap(volume, colormap)
    if cmap == "rgb":
        raise PreviewError("bad_request", "A colour image has no maximum projection: show its grey levels (L) first.")
    if cmap == "labels":
        best = None
        for s in slices:
            lab = np.asarray(volume.slice_labels(plan, s))
            best = lab if best is None else _label_max(best, lab)
        table = labels_mod.freesurfer_table() if stats.labels.scheme == "freesurfer" else None
        rgb = labels_mod.colorize(best, stats.labels.binary, table)
    else:
        best = None
        for s in slices:
            v = volume.slice_values(plan, s)
            best = v if best is None else np.fmax(best, v)
        gray = apply_window(best, stats.window)
        rgb = np.repeat(gray[:, :, None], 3, axis=2)
    rgb = np.ascontiguousarray(rgb, dtype=np.uint8)
    return RenderedSlice(plan.view, slices.start, rgb.shape[1], rgb.shape[0], cmap, rgb.tobytes())


def ray_max(volume: NiftiVolume, plan: ViewPlan, grid, ijk, slices: range) -> list[int]:
    """The grid point of the view's ray through ``ijk`` (along its slice axis,
    over ``slices``) whose voxel has the largest value (the first such);
    ``ijk`` when no voxel there has a finite value."""
    best = None
    for s in slices:
        g = list(ijk)
        g[plan.slice_axis] = s
        voxel = grid.nearest(grid.to_voxel([float(c) for c in g])) if grid.resampled else g
        if voxel is None:
            continue
        v = volume.value_at(voxel)
        if v is None:
            continue
        if best is None or best[1] < v:
            best = (g, v)
    return list(ijk) if best is None else best[0]
