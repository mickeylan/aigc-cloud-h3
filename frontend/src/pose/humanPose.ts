// 人体摆姿工具：两段骨 IK、注视、左右镜像、单人/双人预设与跨角色接触。
// 全部基于规范骨名（humanRig），内置骨骼人物、MPFB、Mixamo、VRM 共用。
// 方向一律在“角色坐标系”里描述：X=角色左侧，Y=上，Z=角色正前方（与内置人物一致）。
import * as THREE from "three";
import { bindWorldMatrices, canonicalChild, mirrorCanonical, primarySkinnedMesh, resolveHumanRig, restoreBindPose, type CanonicalBone, type HumanRig, type Side } from "./humanRig";

const v3 = (x = 0, y = 0, z = 0) => new THREE.Vector3(x, y, z);
const worldPos = (n: THREE.Object3D) => n.getWorldPosition(v3());
const worldQuat = (n: THREE.Object3D) => n.getWorldQuaternion(new THREE.Quaternion());
function setWorldQuat(n: THREE.Object3D, q: THREE.Quaternion) {
  n.quaternion.copy(n.parent ? worldQuat(n.parent).invert().multiply(q) : q).normalize();
  n.updateWorldMatrix(false, true);
}
function aimSegment(bone: THREE.Bone, child: THREE.Object3D, desiredWorld: THREE.Vector3) {
  const from = worldPos(child).sub(worldPos(bone));
  if (from.lengthSq() < 1e-10 || desiredWorld.lengthSq() < 1e-10) return;
  setWorldQuat(bone, new THREE.Quaternion().setFromUnitVectors(from.normalize(), desiredWorld.clone().normalize()).multiply(worldQuat(bone)));
}

/** 角色坐标 → 世界方向。 */
export function characterToWorldDir(rig: HumanRig, local: THREE.Vector3) { return local.clone().applyQuaternion(worldQuat(rig.root)).normalize(); }
export function characterToWorldPoint(rig: HumanRig, local: THREE.Vector3) { rig.root.updateWorldMatrix(true, false); return local.clone().applyMatrix4(rig.root.matrixWorld); }

/** 绑定姿势下每根骨的世界旋转（由 boneInverses 还原，不依赖当前姿势）。 */
function bindWorldQuats(rig: HumanRig) {
  const mesh = primarySkinnedMesh(rig.root);
  const result = new Map<THREE.Bone, THREE.Quaternion>();
  if (!mesh) return result;
  bindWorldMatrices(mesh).forEach((m, i) => {
    const q = new THREE.Quaternion(); m.decompose(v3(), q, v3());
    result.set(mesh.skeleton.bones[i]!, q);
  });
  return result;
}

/** 回到绑定姿势（髋部位置一并还原）。 */
export function resetToBindPose(rig: HumanRig) {
  const mesh = primarySkinnedMesh(rig.root);
  if (mesh) restoreBindPose(mesh);
  rig.root.updateMatrixWorld(true);
}

export type Limb = `${Side}Arm` | `${Side}Leg`;
function limbChain(rig: HumanRig, limb: Limb) {
  const side = limb.startsWith("left") ? "left" : "right";
  const arm = limb.endsWith("Arm");
  const names = (arm ? ["UpperArm", "ForeArm", "Hand"] : ["Thigh", "Shin", "Foot"]).map(n => `${side}${n}` as CanonicalBone);
  return names.map(n => rig.bones.get(n)!) as [THREE.Bone, THREE.Bone, THREE.Bone];
}

/**
 * 两段骨 IK：把手腕/脚踝移到世界坐标 target；pole 为肘/膝朝向（角色坐标，默认肘向后、膝向前）。
 * 超出臂长时沿方向伸直到最远处，不拉伸骨骼。返回末端与目标的剩余距离（米）。
 */
export function solveLimbIK(rig: HumanRig, limb: Limb, target: THREE.Vector3, poleLocal?: THREE.Vector3): number {
  const [upper, lower, end] = limbChain(rig, limb);
  rig.root.updateMatrixWorld(true);
  const a = worldPos(upper), b = worldPos(lower), c = worldPos(end);
  const l1 = a.distanceTo(b), l2 = b.distanceTo(c);
  const toTarget = target.clone().sub(a);
  const dist = THREE.MathUtils.clamp(toTarget.length(), Math.abs(l1 - l2) + 1e-4, l1 + l2 - 1e-4);
  const axis = toTarget.lengthSq() > 1e-10 ? toTarget.normalize() : characterToWorldDir(rig, v3(0, -1, 0));
  const pole = characterToWorldDir(rig, poleLocal ?? (limb.endsWith("Arm") ? v3(0, -0.3, -1) : v3(0, 0, 1)));
  pole.addScaledVector(axis, -pole.dot(axis));
  if (pole.lengthSq() < 1e-8) pole.copy(characterToWorldDir(rig, v3(0, 0, 1))).addScaledVector(axis, -axis.z);
  pole.normalize();
  const along = (l1 * l1 - l2 * l2 + dist * dist) / (2 * dist);
  const elbow = a.clone().addScaledVector(axis, along).addScaledVector(pole, Math.sqrt(Math.max(0, l1 * l1 - along * along)));
  aimSegment(upper, lower, elbow.clone().sub(a));
  aimSegment(lower, end, a.clone().addScaledVector(axis, dist).sub(worldPos(lower)));
  return worldPos(end).distanceTo(target);
}

/** 头部（以及少量胸、颈）转向世界坐标点。weight 0–1。 */
export function lookAt(rig: HumanRig, target: THREE.Vector3, weight = 1) {
  const bind = bindWorldQuats(rig);
  const rootQ = worldQuat(rig.root);
  const parts: [CanonicalBone, number][] = [["chest", 0.2], ["neck", 0.3], ["head", 0.5]];
  for (const [name, share] of parts) {
    const bone = rig.bones.get(name);
    const rest = bone && bind.get(bone);
    if (!bone || !rest) continue;
    rig.root.updateMatrixWorld(true);
    // 骨当前“正前方” = 当前旋转相对绑定旋转的增量作用在角色正前方上。
    const delta = worldQuat(bone).multiply(rest.clone().invert());
    const forward = v3(0, 0, 1).applyQuaternion(rootQ).applyQuaternion(delta);
    const desired = target.clone().sub(worldPos(rig.bones.get("head")!)).normalize();
    if (desired.lengthSq() < 1e-8) return;
    const turn = new THREE.Quaternion().setFromUnitVectors(forward.normalize(), desired);
    const partial = new THREE.Quaternion().slerp(turn, Math.min(1, share * weight / (1 - parts.slice(0, parts.findIndex(p => p[0] === name)).reduce((s, p) => s + p[1], 0))));
    setWorldQuat(bone, partial.multiply(worldQuat(bone)));
  }
}

/** 左右镜像当前姿势（基于绑定姿势对称的假设）。 */
export function mirrorPose(rig: HumanRig) {
  const bind = bindWorldQuats(rig);
  const rootQ = worldQuat(rig.root), rootInv = rootQ.clone().invert();
  rig.root.updateMatrixWorld(true);
  // 先记录所有骨在角色坐标系中的增量，再一次性写入，避免左右互相覆盖。
  const deltas = new Map<CanonicalBone, THREE.Quaternion>();
  rig.bones.forEach((bone, name) => {
    const rest = bind.get(bone); if (!rest) return;
    const d = rootInv.clone().multiply(worldQuat(bone)).multiply(rest.clone().invert()).multiply(rootQ);
    deltas.set(name, new THREE.Quaternion(d.x, -d.y, -d.z, d.w)); // 关于 YZ 平面镜像
  });
  const hips = rig.bones.get("hips")!;
  const hipsLocal = hips.position.clone();
  const order = [...rig.bones.entries()].sort((a, b) => depth(a[1]) - depth(b[1]));
  for (const [name, bone] of order) {
    const d = deltas.get(mirrorCanonical(name)); const rest = bind.get(bone);
    if (!d || !rest) continue;
    setWorldQuat(bone, rootQ.clone().multiply(d).multiply(rootInv).multiply(rest));
  }
  // 髋部横向位移也镜像（在角色坐标里翻转 X）。
  const parent = hips.parent!;
  const local = rig.root.worldToLocal(parent.localToWorld(hipsLocal.clone()));
  local.x = -local.x;
  hips.position.copy(parent.worldToLocal(rig.root.localToWorld(local)));
  rig.root.updateMatrixWorld(true);
}
function depth(n: THREE.Object3D) { let d = 0; for (let p = n.parent; p; p = p.parent) d++; return d; }

// ---------- 单人预设 ----------
type Dir = [number, number, number];
interface PosePreset { label: string; hipsDrop?: number; hipsForward?: number; segments: Partial<Record<CanonicalBone, Dir>>; }
const sym = (left: Partial<Record<string, Dir>>) => {
  const out: Partial<Record<CanonicalBone, Dir>> = {};
  for (const [k, d] of Object.entries(left)) { out[`left${k}` as CanonicalBone] = d!; out[`right${k}` as CanonicalBone] = [-d![0], d![1], d![2]]; }
  return out;
};
export const singlePosePresets = {
  stand: { label: "站立", segments: sym({ UpperArm: [0.15, -1, 0], ForeArm: [0.1, -1, 0.1], Thigh: [0, -1, 0], Shin: [0, -1, 0] }) },
  sit: { label: "坐", hipsDrop: 0.45, hipsForward: -0.05, segments: { spine: [0, 1, 0.05], ...sym({ UpperArm: [0.15, -1, 0.15], ForeArm: [0.05, -0.2, 1], Thigh: [0.08, 0, 1], Shin: [0, -1, 0.05] }) } },
  kneel: { label: "跪", hipsDrop: 0.4, segments: { spine: [0, 1, 0], ...sym({ UpperArm: [0.15, -1, 0.05], ForeArm: [0.1, -1, 0.15], Thigh: [0.05, -1, 0.05], Shin: [0, 0, -1] }) } },
  squat: { label: "蹲", hipsDrop: 0.5, hipsForward: -0.1, segments: { spine: [0, 1, 0.4], ...sym({ UpperArm: [0.2, -0.6, 0.8], ForeArm: [0, -0.3, 1], Thigh: [0.25, 0.3, 1], Shin: [0, -1, -0.3] }) } },
  fistSalute: { label: "抱拳", segments: { ...sym({ UpperArm: [0.3, -0.8, 0.5], Thigh: [0, -1, 0], Shin: [0, -1, 0] }), leftForeArm: [-0.8, 0.35, 0.5], rightForeArm: [0.8, 0.35, 0.5] } },
  drawSword: { label: "拔剑", segments: { ...sym({ Thigh: [0.05, -1, 0], Shin: [0, -1, 0] }), leftUpperArm: [0.2, -1, -0.1], leftForeArm: [-0.3, -0.6, 0.4], rightUpperArm: [-0.2, -0.5, 0.6], rightForeArm: [0.6, -0.5, 0.2] } },
  point: { label: "指向", segments: { ...sym({ UpperArm: [0.15, -1, 0], ForeArm: [0.1, -1, 0.1], Thigh: [0, -1, 0], Shin: [0, -1, 0] }), rightUpperArm: [-0.25, 0.1, 1], rightForeArm: [-0.15, 0.1, 1] } },
  fall: { label: "倒地", hipsDrop: 0.75, segments: { spine: [0, 0.15, -1], chest: [0, 0.1, -1], neck: [0, 0.1, -1], ...sym({ UpperArm: [0.9, 0, -0.3], ForeArm: [0.8, 0.2, -0.4], Thigh: [0.15, 0.05, 1], Shin: [0.05, -0.1, 1] }) } },
} satisfies Record<string, PosePreset>;
export type SinglePoseId = keyof typeof singlePosePresets;

/** 套用单人预设：先回绑定姿势，再按骨段方向逐段对齐（父优先），最后按比例降低髋部。 */
export function applySinglePreset(rig: HumanRig, id: SinglePoseId) {
  const preset: PosePreset = singlePosePresets[id];
  resetToBindPose(rig);
  const hips = rig.bones.get("hips")!;
  const hipsHeight = worldPos(hips).sub(worldPos(rig.root)).dot(characterToWorldDir(rig, v3(0, 1, 0)));
  const entries = Object.entries(preset.segments) as [CanonicalBone, Dir][];
  entries.sort((a, b) => depth(rig.bones.get(a[0]) ?? rig.root) - depth(rig.bones.get(b[0]) ?? rig.root));
  for (const [name, dir] of entries) {
    const bone = rig.bones.get(name); const child = bone && canonicalChild(rig, name);
    if (!bone || !child) continue;
    rig.root.updateMatrixWorld(true);
    aimSegment(bone, child, characterToWorldDir(rig, v3(...dir)));
  }
  if (preset.hipsDrop || preset.hipsForward) {
    const shift = characterToWorldDir(rig, v3(0, -1, 0)).multiplyScalar((preset.hipsDrop ?? 0) * hipsHeight)
      .add(characterToWorldDir(rig, v3(0, 0, 1)).multiplyScalar((preset.hipsForward ?? 0) * hipsHeight));
    const target = worldPos(hips).add(shift);
    hips.position.copy(hips.parent!.worldToLocal(target));
  }
  rig.root.updateMatrixWorld(true);
}

// ---------- 手型预设 ----------
// 角度为各指第 1/2/3 节向掌心弯曲的度数；只动手指骨，手腕与手臂不动。
type FingerCurl = [number, number, number];
interface HandPreset { label: string; fingers: Record<"Index" | "Middle" | "Ring" | "Pinky", FingerCurl>; thumb: FingerCurl; }
const curl = (c: FingerCurl) => ({ Index: c, Middle: c, Ring: c, Pinky: c });
export const handPosePresets = {
  open: { label: "张开", fingers: curl([3, 3, 2]), thumb: [0, 0, 0] },
  fist: { label: "握拳", fingers: curl([80, 95, 60]), thumb: [25, 40, 40] },
  grip: { label: "握持", fingers: curl([45, 60, 35]), thumb: [15, 25, 20] },
  point: { label: "指", fingers: { ...curl([80, 95, 60]), Index: [0, 0, 0] }, thumb: [25, 40, 40] },
  swordHold: { label: "握剑", fingers: { ...curl([60, 75, 45]), Index: [45, 60, 35] }, thumb: [25, 35, 30] },
} satisfies Record<string, HandPreset>;
export type HandPoseId = keyof typeof handPosePresets;

export function hasFingers(rig: HumanRig) {
  return (["left", "right"] as const).every(side => (["Index1", "Middle1", "Pinky1", "Thumb1"] as const).every(f => rig.bones.has(`${side}${f}` as CanonicalBone)));
}

/** 套用手型：手指先回到绑定时的局部旋转，再绕“掌心弯曲轴”逐节弯曲。没有手指骨的人物抛错。 */
export function applyHandPreset(rig: HumanRig, side: Side | "both", id: HandPoseId) {
  if (!hasFingers(rig)) throw new Error("该人物没有手指骨骼，不能套手型（标准人体、Mixamo、VRM 才有）");
  const preset: HandPreset = handPosePresets[id];
  const bind = bindWorldQuats(rig);
  for (const s of side === "both" ? (["left", "right"] as const) : [side]) {
    const bone = (name: string) => rig.bones.get(`${s}${name}` as CanonicalBone);
    const fingerBones = (["Thumb", "Index", "Middle", "Ring", "Pinky"] as const).flatMap(f => ([1, 2, 3] as const).map(n => bone(`${f}${n}`))).filter((b): b is THREE.Bone => !!b);
    for (const b of fingerBones) {
      const own = bind.get(b), parent = b.parent && bind.get(b.parent as THREE.Bone);
      if (own && parent) b.quaternion.copy(parent.clone().invert().multiply(own));
    }
    rig.root.updateMatrixWorld(true);
    const hand = worldPos(bone("Hand")!);
    const along = worldPos(bone("Middle1")!).sub(hand).normalize();
    const across = worldPos(bone("Pinky1")!).sub(worldPos(bone("Index1")!)).normalize();
    // 手的手性：左手 (食指→小指)×(手腕→手指) 指向掌心，右手相反；与人物朝向无关。
    const palm = across.clone().cross(along).multiplyScalar(s === "left" ? 1 : -1).normalize();
    const fingerAxis = along.clone().cross(palm).normalize();
    const palmCenter = hand.clone().add(worldPos(bone("Middle1")!)).multiplyScalar(0.5).addScaledVector(palm, 0.02);
    const thumbBase = worldPos(bone("Thumb1")!);
    const thumbChild = bone("Thumb2") ?? bone("Thumb1")!;
    const thumbAxis = worldPos(thumbChild).sub(thumbBase).cross(palmCenter.sub(thumbBase)).normalize();
    const bend = (b: THREE.Bone | undefined, axis: THREE.Vector3, degrees: number) => {
      if (!b || !degrees || axis.lengthSq() < 1e-8) return;
      setWorldQuat(b, new THREE.Quaternion().setFromAxisAngle(axis, THREE.MathUtils.degToRad(degrees)).multiply(worldQuat(b)));
    };
    for (const [finger, angles] of Object.entries(preset.fingers)) angles.forEach((deg, i) => bend(bone(`${finger}${i + 1}`), fingerAxis, deg));
    preset.thumb.forEach((deg, i) => bend(bone(`Thumb${i + 1}`), thumbAxis, deg));
  }
  rig.root.updateMatrixWorld(true);
}

// ---------- 跨角色接触与双人预设 ----------
export type BodyPart = "head" | "chest" | "chestBack" | "backL" | "backR" | "shoulderL" | "shoulderR" | "upperArmL" | "upperArmR" | "waist" | "waistBack" | "waistBackL" | "waistBackR" | "handL" | "handR";
/** 另一角色身体部位的世界坐标（体表近似：骨位置 + 角色坐标偏移，按身高缩放）。 */
export function bodyPartPoint(rig: HumanRig, part: BodyPart): THREE.Vector3 {
  rig.root.updateMatrixWorld(true);
  const height = worldPos(rig.bones.get("head")!).sub(worldPos(rig.root)).length() / 0.87 || 1.75;
  const k = height / 1.75;
  const at = (bone: CanonicalBone, off: Dir) => worldPos(rig.bones.get(bone) ?? rig.bones.get("spine")!).add(characterToWorldDir(rig, v3(...off)).multiplyScalar(v3(...off).length() * k));
  switch (part) {
    case "head": return at("head", [0, 0.08, 0.1]);
    case "chest": return at("chest", [0, 0.1, 0.15]);
    case "chestBack": return at("chest", [0, 0.1, -0.15]);
    // 拥抱时手落在背部偏同侧，而不是脊柱正中。
    case "backL": return at("chest", [0.12, 0.08, -0.1]);
    case "backR": return at("chest", [-0.12, 0.08, -0.1]);
    case "waistBackL": return at("spine", [0.12, 0, -0.09]);
    case "waistBackR": return at("spine", [-0.12, 0, -0.09]);
    case "shoulderL": return at("leftUpperArm", [0, 0.06, 0]);
    case "shoulderR": return at("rightUpperArm", [0, 0.06, 0]);
    case "upperArmL": return at("leftForeArm", [0.05, 0.12, 0]);
    case "upperArmR": return at("rightForeArm", [-0.05, 0.12, 0]);
    case "waist": return at("spine", [0, 0, 0.14]);
    case "waistBack": return at("spine", [0, 0, -0.14]);
    case "handL": return worldPos(rig.bones.get("leftHand")!);
    case "handR": return worldPos(rig.bones.get("rightHand")!);
  }
}

export interface ContactSpec { limb: Limb; part: BodyPart; pole?: Dir }
/** 把本角色的一只手/脚贴到另一角色的身体部位；返回剩余距离（>0.03 米表示够不着）。 */
export function applyContact(source: HumanRig, target: HumanRig, spec: ContactSpec) {
  return solveLimbIK(source, spec.limb, bodyPartPoint(target, spec.part), spec.pole ? v3(...spec.pole) : undefined);
}

interface PairPreset { label: string; /** B 相对 A 的位置（A 的角色坐标，按 A 身高缩放）与朝向（弧度，绕 Y） */ offset: Dir; facing: number; a?: SinglePoseId; b?: SinglePoseId; contacts: { who: "a" | "b"; spec: ContactSpec }[]; }
export const pairPosePresets = {
  support: { label: "搀扶", offset: [0.42, 0, 0], facing: 0, contacts: [
    { who: "a", spec: { limb: "leftArm", part: "shoulderR", pole: [0, -1, -0.3] } },
    { who: "b", spec: { limb: "rightArm", part: "waistBack", pole: [0, -1, 0] } },
    { who: "b", spec: { limb: "leftArm", part: "upperArmL", pole: [0, -1, -0.5] } },
  ] },
  // 面对面时 A 的左手绕到 B 的右后背，B 的左手绕到 A 的右后腰。
  hug: { label: "拥抱", offset: [0, 0, 0.27], facing: Math.PI, contacts: [
    { who: "a", spec: { limb: "leftArm", part: "backR", pole: [0.6, -0.5, 0] } },
    { who: "a", spec: { limb: "rightArm", part: "backL", pole: [-0.6, -0.5, 0] } },
    { who: "b", spec: { limb: "leftArm", part: "waistBackR", pole: [0.6, -0.5, 0] } },
    { who: "b", spec: { limb: "rightArm", part: "waistBackL", pole: [-0.6, -0.5, 0] } },
  ] },
  // 站距按臂长（约 0.3×身高）留出肘部微屈，避免够不着对方胸口。
  push: { label: "推搡", offset: [0, 0, 0.45], facing: Math.PI, contacts: [
    { who: "a", spec: { limb: "leftArm", part: "chest", pole: [0.3, -1, 0] } },
    { who: "a", spec: { limb: "rightArm", part: "chest", pole: [-0.3, -1, 0] } },
  ] },
  // 出拳打到对方面前需要臂长内的站距；身高差大时仍可能够不着，由残差提示。
  fight: { label: "对打（出拳/格挡）", offset: [0, 0, 0.45], facing: Math.PI, contacts: [
    { who: "a", spec: { limb: "rightArm", part: "head", pole: [-0.3, -1, 0] } },
    { who: "b", spec: { limb: "leftArm", part: "handR", pole: [0.5, -1, 0] } },
  ] },
  handover: { label: "递物", offset: [0, 0, 0.6], facing: Math.PI, contacts: [
    { who: "b", spec: { limb: "rightArm", part: "handR", pole: [-0.3, -1, 0] } },
  ] },
} satisfies Record<string, PairPreset>;
export type PairPoseId = keyof typeof pairPosePresets;

/**
 * 双人预设：A 不动，把 B 移到 A 旁边的相对站位并转向，然后按接触表逐个解 IK。
 * “递物”先让 A 伸出右手，再让 B 的手去接。返回每个接触的剩余距离。
 */
export function applyPairPreset(a: HumanRig, b: HumanRig, id: PairPoseId) {
  const preset: PairPreset = pairPosePresets[id];
  applySinglePreset(a, preset.a ?? "stand");
  applySinglePreset(b, preset.b ?? "stand");
  const heightA = worldPos(a.bones.get("head")!).sub(worldPos(a.root)).length() / 0.87;
  const offset = v3(...preset.offset).multiplyScalar(heightA / 1.75);
  const worldOffset = offset.applyQuaternion(worldQuat(a.root));
  const parentB = b.root.parent;
  const targetWorld = worldPos(a.root).add(worldOffset);
  b.root.position.copy(parentB ? parentB.worldToLocal(targetWorld) : targetWorld);
  b.root.quaternion.copy(worldQuat(a.root).multiply(new THREE.Quaternion().setFromAxisAngle(v3(0, 1, 0), preset.facing)));
  if (parentB) b.root.quaternion.premultiply(worldQuat(parentB).invert());
  b.root.updateMatrixWorld(true);
  if (id === "handover") {
    const mid = bodyPartPoint(a, "chest").lerp(bodyPartPoint(b, "chest"), 0.5);
    solveLimbIK(a, "rightArm", mid, v3(-0.3, -1, 0));
  }
  if (id === "fight") applySinglePreset(b, "stand");
  return preset.contacts.map(({ who, spec }) => who === "a" ? applyContact(a, b, spec) : applyContact(b, a, spec));
}

export { resolveHumanRig };
