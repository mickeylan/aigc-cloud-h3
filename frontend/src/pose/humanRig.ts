// 人体骨骼映射表：把内置骨骼人物、MPFB game_engine、Mixamo 与 VRM 人形骨统一到一套规范骨名，
// 体型烘焙、IK、预设姿势、镜像和接触都只认规范骨名，新旧人物共用同一套工具。
import * as THREE from "three";

const sides = ["left", "right"] as const;
export type Side = typeof sides[number];
const fingers = ["Thumb", "Index", "Middle", "Ring", "Pinky"] as const;
export type FingerName = typeof fingers[number];

export const centerBones = ["hips", "spine", "chest", "upperChest", "neck", "head"] as const;
export const limbBones = ["Clavicle", "UpperArm", "ForeArm", "Hand", "Thigh", "Shin", "Foot", "Toe"] as const;
type SidedLimb = `${Side}${typeof limbBones[number]}`;
type SidedFinger = `${Side}${FingerName}${1 | 2 | 3}`;
export type CanonicalBone = typeof centerBones[number] | SidedLimb | SidedFinger;

export const allCanonicalBones: CanonicalBone[] = [
  ...centerBones,
  ...sides.flatMap(side => limbBones.map(limb => `${side}${limb}` as SidedLimb)),
  ...sides.flatMap(side => fingers.flatMap(finger => ([1, 2, 3] as const).map(n => `${side}${finger}${n}` as SidedFinger))),
];
export const requiredCanonicalBones: CanonicalBone[] = [
  "hips", "spine", "head",
  ...sides.flatMap(side => (["UpperArm", "ForeArm", "Hand", "Thigh", "Shin", "Foot"] as const).map(limb => `${side}${limb}` as SidedLimb)),
];

export type HumanRigKind = "riggedPerson" | "mpfb" | "mixamo" | "vrm" | "generic";
export interface HumanRig {
  root: THREE.Object3D;
  kind: HumanRigKind;
  bones: Map<CanonicalBone, THREE.Bone>;
  /** Reverse lookup for any mapped bone. */
  canonicalOf: Map<THREE.Bone, CanonicalBone>;
}

const cap = (value: string) => value[0]!.toUpperCase() + value.slice(1);

/** 规范名 → 各骨架候选名（比较时去掉非字母数字并转小写）。 */
function candidateNames(bone: CanonicalBone): string[] {
  const fixed: Record<string, string[]> = {
    hips: ["hips", "pelvis", "mixamorighips"],
    spine: ["spine", "spine01", "mixamorigspine"],
    chest: ["chest", "spine02", "mixamorigspine1"],
    upperChest: ["upperchest", "spine03", "mixamorigspine2"],
    neck: ["neck", "neck01", "mixamorigneck"],
    head: ["head", "mixamorighead"],
  };
  if (fixed[bone]) return fixed[bone]!;
  const side = bone.startsWith("left") ? "left" : "right";
  const s = side[0]!; // l / r
  const Side = cap(side);
  const rest = bone.slice(side.length);
  const limb: Record<string, string[]> = {
    Clavicle: [`${side}clavicle`, `clavicle${s}`, `mixamorig${side}shoulder`, `${side}shoulder`],
    UpperArm: [`${side}upperarm`, `upperarm${s}`, `mixamorig${side}arm`],
    ForeArm: [`${side}forearm`, `lowerarm${s}`, `mixamorig${side}forearm`, `${side}lowerarm`],
    Hand: [`${side}hand`, `hand${s}`, `mixamorig${side}hand`],
    Thigh: [`${side}thigh`, `thigh${s}`, `mixamorig${side}upleg`, `${side}upperleg`],
    Shin: [`${side}shin`, `calf${s}`, `mixamorig${side}leg`, `${side}lowerleg`],
    Foot: [`${side}foot`, `foot${s}`, `mixamorig${side}foot`],
    Toe: [`${side}toe`, `ball${s}`, `mixamorig${side}toebase`, `${side}toes`],
  };
  if (limb[rest]) return limb[rest]!;
  const finger = rest.slice(0, -1).toLowerCase();
  const n = Number(rest.slice(-1));
  return [`${side}${finger}${n}`, `${finger}0${n}${s}`, `mixamorig${side}hand${finger}${n}`, `${Side}${finger}${n}`.toLowerCase()];
}

const normalizeName = (name: string) => name.toLowerCase().replace(/[^a-z0-9]/g, "");

/** VRM 人形骨名（0.x 与 1.0）→ 规范名；导入时写入 bone.userData.humanBone。 */
export function canonicalFromVrmBone(name: string): CanonicalBone | null {
  const direct: Record<string, CanonicalBone> = { hips: "hips", spine: "spine", chest: "chest", upperChest: "upperChest", neck: "neck", head: "head" };
  if (direct[name]) return direct[name]!;
  const m = /^(left|right)(.+)$/.exec(name);
  if (!m) return null;
  const side = m[1] as Side;
  const part = m[2]!;
  const limb: Record<string, string> = { Shoulder: "Clavicle", UpperArm: "UpperArm", LowerArm: "ForeArm", Hand: "Hand", UpperLeg: "Thigh", LowerLeg: "Shin", Foot: "Foot", Toes: "Toe" };
  if (limb[part]) return `${side}${limb[part]}` as CanonicalBone;
  const f = /^(Thumb|Index|Middle|Ring|Little)(Metacarpal|Proximal|Intermediate|Distal)$/.exec(part);
  if (!f) return null;
  const finger = f[1] === "Little" ? "Pinky" : f[1]!;
  // VRM1 拇指为 Metacarpal/Proximal/Distal，VRM0 为 Proximal/Intermediate/Distal。
  const order = f[1] === "Thumb" && f[2] === "Metacarpal" ? 1 : f[2] === "Proximal" ? (f[1] === "Thumb" ? 2 : 1) : f[2] === "Intermediate" ? 2 : 3;
  return `${side}${finger}${order}` as CanonicalBone;
}

/** 解析一个人物模型的骨架；缺少必需骨时返回 null（调用方据此禁用人体工具）。 */
export function resolveHumanRig(root: THREE.Object3D): HumanRig | null {
  const all: THREE.Bone[] = [];
  root.traverse(node => { if ((node as THREE.Bone).isBone) all.push(node as THREE.Bone); });
  if (!all.length) return null;
  const bones = new Map<CanonicalBone, THREE.Bone>();
  let kind: HumanRigKind = "generic";
  const tagged = all.filter(bone => typeof bone.userData.humanBone === "string");
  if (tagged.length) {
    kind = "vrm";
    for (const bone of tagged) {
      const canonical = canonicalFromVrmBone(bone.userData.humanBone);
      if (canonical && !bones.has(canonical)) bones.set(canonical, bone);
    }
  } else {
    const byName = new Map<string, THREE.Bone[]>();
    for (const bone of all) {
      const key = normalizeName(bone.name);
      byName.set(key, [...(byName.get(key) ?? []), bone]);
    }
    for (const canonical of allCanonicalBones) {
      for (const candidate of candidateNames(canonical)) {
        const found = byName.get(normalizeName(candidate));
        if (found?.length === 1) { bones.set(canonical, found[0]!); break; }
      }
    }
    const names = new Set(all.map(bone => normalizeName(bone.name)));
    kind = names.has("mixamorighips") ? "mixamo" : names.has("pelvis") && names.has("spine01") ? "mpfb" : names.has("hips") && names.has("leftfingers") ? "riggedPerson" : "generic";
  }
  if (requiredCanonicalBones.some(name => !bones.has(name))) return null;
  // 链必须真的是父子关系，否则 IK 与体型烘焙会得到错误结果。
  for (const side of sides) {
    for (const [parent, child] of [["UpperArm", "ForeArm"], ["ForeArm", "Hand"], ["Thigh", "Shin"], ["Shin", "Foot"]] as const) {
      if (bones.get(`${side}${child}` as CanonicalBone)!.parent !== bones.get(`${side}${parent}` as CanonicalBone)) return null;
    }
  }
  const canonicalOf = new Map<THREE.Bone, CanonicalBone>();
  bones.forEach((bone, name) => canonicalOf.set(bone, name));
  return { root, kind, bones, canonicalOf };
}

/** 左右对称骨（中线骨返回自身）。 */
export function mirrorCanonical(bone: CanonicalBone): CanonicalBone {
  if (bone.startsWith("left")) return `right${bone.slice(4)}` as CanonicalBone;
  if (bone.startsWith("right")) return `left${bone.slice(5)}` as CanonicalBone;
  return bone;
}

/** 规范链上的“下一个关节”，用于确定骨段方向；末端骨返回 null。 */
export function canonicalChild(rig: HumanRig, bone: CanonicalBone): THREE.Bone | null {
  const pick = (...names: CanonicalBone[]) => { for (const name of names) { const found = rig.bones.get(name); if (found) return found; } return null; };
  const side = bone.startsWith("left") ? "left" : bone.startsWith("right") ? "right" : "";
  const rest = side ? bone.slice(side.length) : bone;
  switch (rest) {
    case "hips": return pick("spine");
    case "spine": return pick("chest", "upperChest", "neck");
    case "chest": return pick("upperChest", "neck");
    case "upperChest": return pick("neck");
    case "neck": return pick("head");
    case "Clavicle": return pick(`${side}UpperArm` as CanonicalBone);
    case "UpperArm": return pick(`${side}ForeArm` as CanonicalBone);
    case "ForeArm": return pick(`${side}Hand` as CanonicalBone);
    case "Hand": return pick(`${side}Middle1` as CanonicalBone);
    case "Thigh": return pick(`${side}Shin` as CanonicalBone);
    case "Shin": return pick(`${side}Foot` as CanonicalBone);
    case "Foot": return pick(`${side}Toe` as CanonicalBone);
    default: {
      const finger = /^(Thumb|Index|Middle|Ring|Pinky)([12])$/.exec(rest);
      if (finger) return pick(`${side}${finger[1]}${Number(finger[2]) + 1}` as CanonicalBone);
      // 末端骨（头、趾、指尖）：退回第一个子骨。
      const own = rig.bones.get(bone);
      return (own?.children.find(child => (child as THREE.Bone).isBone) as THREE.Bone | undefined) ?? null;
    }
  }
}

function depth(node: THREE.Object3D) { let d = 0; for (let p = node.parent; p; p = p.parent) d++; return d; }

/**
 * 绑定姿势下每根骨“此刻”应在的世界矩阵：人物整体移动过也成立。
 * 静止时蒙皮世界坐标 = mesh.matrixWorld · v，故骨世界 = mesh.matrixWorld · bindMatrix⁻¹ · boneInverse⁻¹。
 * 不用 Skeleton.pose()：它假定人物自绑定以来没有被移动。
 */
export function bindWorldMatrices(mesh: THREE.SkinnedMesh): THREE.Matrix4[] {
  mesh.updateWorldMatrix(true, false);
  const base = mesh.matrixWorld.clone().multiply(mesh.bindMatrix.clone().invert());
  return mesh.skeleton.boneInverses.map(inverse => base.clone().multiply(inverse.clone().invert()));
}

/** 把骨架放回绑定姿势（含髋部位置）。 */
export function restoreBindPose(mesh: THREE.SkinnedMesh) {
  const worlds = bindWorldMatrices(mesh);
  const order = mesh.skeleton.bones.map((bone, i) => ({ bone, world: worlds[i]! })).sort((a, b) => depth(a.bone) - depth(b.bone));
  for (const { bone, world } of order) {
    if (!bone.parent) continue;
    bone.parent.updateWorldMatrix(true, false);
    bone.matrix.copy(bone.parent.matrixWorld).invert().multiply(world);
    bone.matrix.decompose(bone.position, bone.quaternion, bone.scale);
    bone.updateMatrixWorld(true);
  }
}

/** 人物主 SkinnedMesh（含最多顶点的蒙皮网格）。 */
export function primarySkinnedMesh(root: THREE.Object3D): THREE.SkinnedMesh | null {
  let best: THREE.SkinnedMesh | null = null;
  root.traverse(node => {
    const mesh = node as THREE.SkinnedMesh;
    if (!mesh.isSkinnedMesh) return;
    if (!best || mesh.geometry.getAttribute("position").count > best.geometry.getAttribute("position").count) best = mesh;
  });
  return best;
}
