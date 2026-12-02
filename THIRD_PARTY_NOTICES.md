# Third-party sources and asset notices

## Pose editor modules

`frontend/src/pose/humanRig.ts`, `humanPose.ts`, `ikHandles.ts`, and `standardHumans.ts` were adapted from `frontend/src/studio/scene3d/humans/` in the author's `new-aigc-comfyui-minimax-h3` repository. Its `frontend/src/studio/THIRD_PARTY_NOTICES.md` identifies the scene3d source (excluding separately listed Toonflow modules) as ArtCraft-derived, dual MIT / Apache-2.0. This port does not include the Toonflow modules.

Local changes include import adaptation, an independent helper-size function, and transform-gizmo interaction handling. The new React host is `frontend/src/components/PoseStudio.tsx`.

Source provenance was checked against the local old repository's studio notices. Confirm the canonical upstream and retain applicable copyright/license texts before release.

This notice records inspected provenance; it is not a completed distribution-license audit.

## Bundled standard human meshes

- Files: `frontend/src/pose/assets/mpfb-male.glb`, `mpfb-female.glb`.
- Source: MPFB 2.0.18 / MakeHuman community base meshes, macro targets, game_engine skeleton and weights, exported in the old project by `scripts/mpfb_export_humans.py`.
- Asset license: CC0 1.0, as recorded by the old project's studio notices.
- MPFB: https://github.com/makehumancommunity/mpfb2
- CC0: https://creativecommons.org/publicdomain/zero/1.0/

MPFB application code is GPL-3.0-or-later and is not included here. Only exported asset files are bundled. These are base human meshes, not clothed or styled production characters.

## Three.js

Three.js 0.180.0 is used for local rendering, GLTF loading, OrbitControls and TransformControls. License: MIT. Its license is supplied in `frontend/node_modules/three/LICENSE`; preserve the license text in redistributed packages.

Project: https://github.com/mrdoob/three.js
