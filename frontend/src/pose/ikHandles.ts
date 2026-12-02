// 人体 IK 拖拽：手、脚、髋各挂一个绿色手柄，拖手柄时肢体按两段骨 IK 弯折；
// 可钉住双脚（拖髋下蹲、转身时脚不离地）。手柄是编辑器辅助物，不进参考图与导出。
import * as THREE from "three";
import { TransformControls } from "three/examples/jsm/controls/TransformControls.js";
// Adapted from the original pose editor helper; keep this module browser-only.
const boneSphereWorldRadius = (distance: number) => Math.max(0.018, distance * 0.012);
import { resolveHumanRig, type HumanRig } from "./humanRig";
import { solveLimbIK, type Limb } from "./humanPose";

export type IKHandle = "hips" | "leftHand" | "rightHand" | "leftFoot" | "rightFoot";
export type FootHandle = "leftFoot" | "rightFoot";
export type FootPins = Partial<Record<FootHandle, THREE.Vector3>>;
export const IK_HANDLE_NAME = "__HumanIKHandle__";
export const ikHandleLabels: Record<IKHandle, string> = { hips: "髋部", leftHand: "左手", rightHand: "右手", leftFoot: "左脚", rightFoot: "右脚" };
const handleLimb: Record<Exclude<IKHandle, "hips">, Limb> = { leftHand: "leftArm", rightHand: "rightArm", leftFoot: "leftLeg", rightFoot: "rightLeg" };
const handleBone = { hips: "hips", leftHand: "leftHand", rightHand: "rightHand", leftFoot: "leftFoot", rightFoot: "rightFoot" } as const;
const feet: FootHandle[] = ["leftFoot", "rightFoot"];

export function ikHandleWorld(rig: HumanRig, handle: IKHandle) {
  rig.root.updateMatrixWorld(true);
  return rig.bones.get(handleBone[handle])!.getWorldPosition(new THREE.Vector3());
}

function solveKeepingEnd(rig: HumanRig, limb: Limb, target: THREE.Vector3) {
  // 末端（手掌/脚掌）保持世界朝向：拖手不扭腕，钉脚不翻脚。
  const end = rig.bones.get(limb === "leftArm" ? "leftHand" : limb === "rightArm" ? "rightHand" : limb === "leftLeg" ? "leftFoot" : "rightFoot")!;
  const keep = end.getWorldQuaternion(new THREE.Quaternion());
  const residual = solveLimbIK(rig, limb, target);
  end.quaternion.copy(end.parent!.getWorldQuaternion(new THREE.Quaternion()).invert().multiply(keep));
  end.updateMatrixWorld(true);
  return residual;
}

/**
 * 把一个手柄移到世界坐标 world：手脚解 IK，髋部整体平移；钉住的脚随后重新解 IK 回到钉点。
 * 返回被拖末端与目标的剩余距离（髋部恒为 0）。
 */
export function dragIKHandle(rig: HumanRig, handle: IKHandle, world: THREE.Vector3, pins: FootPins = {}) {
  let residual = 0;
  if (handle === "hips") {
    const hips = rig.bones.get("hips")!;
    hips.parent!.updateWorldMatrix(true, false);
    hips.position.copy(hips.parent!.worldToLocal(world.clone()));
    rig.root.updateMatrixWorld(true);
  } else residual = solveKeepingEnd(rig, handleLimb[handle], world);
  for (const foot of feet) {
    const pin = pins[foot];
    if (pin && foot !== handle) solveKeepingEnd(rig, handleLimb[foot], pin);
  }
  return residual;
}

export interface HumanIKHelperOptions {
  camera: THREE.Camera;
  domElement: HTMLElement;
  scene: THREE.Scene;
  /** 拖动开始/结束：外部暂停轨道控制并记录历史。 */
  onDragChange: (dragging: boolean) => void;
  /** 拖动中姿势变化（用于刷新 FK 红球等）。 */
  onChange?: () => void;
}

export class HumanIKHelper {
  private readonly scene: THREE.Scene;
  private readonly controls: TransformControls;
  private readonly raycaster = new THREE.Raycaster();
  private readonly markers = new Map<IKHandle, THREE.Mesh>();
  private rig: HumanRig | null = null;
  private active: IKHandle | null = null;
  private pins: FootPins = {};
  private helperAdded = false;

  constructor({ camera, domElement, scene, onDragChange, onChange }: HumanIKHelperOptions) {
    this.scene = scene;
    this.controls = new TransformControls(camera, domElement);
    this.controls.setMode("translate");
    this.controls.setSpace("world");
    this.controls.setSize(0.6);
    this.controls.getHelper().userData.poseEditorHelper = true;
    this.controls.addEventListener("dragging-changed", event => {
      const dragging = Boolean((event as { value?: boolean }).value);
      onDragChange(dragging);
      if (!dragging) this.refresh();
    });
    this.controls.addEventListener("objectChange", () => {
      const rig = this.rig, handle = this.active, marker = handle && this.markers.get(handle);
      if (!rig || !handle || !marker) return;
      const world = marker.getWorldPosition(new THREE.Vector3());
      dragIKHandle(rig, handle, world, this.pins);
      if (handle === "leftFoot" || handle === "rightFoot") { if (this.pins[handle]) this.pins[handle] = world.clone(); }
      this.placeMarkers(handle);
      onChange?.();
    });
  }

  /** 切换到某个人物；不是可识别的人体骨架时返回 false。 */
  setTarget(root: THREE.Object3D) {
    this.clear();
    const rig = resolveHumanRig(root);
    if (!rig) return false;
    this.rig = rig;
    const geometry = new THREE.SphereGeometry(1, 16, 12);
    for (const handle of Object.keys(handleBone) as IKHandle[]) {
      const marker = new THREE.Mesh(geometry, new THREE.MeshBasicMaterial({ color: handle === "hips" ? 0xf5c542 : 0x34d399, depthTest: false, transparent: true }));
      marker.name = IK_HANDLE_NAME;
      marker.userData.poseEditorHelper = true;
      marker.userData.ikHandle = handle;
      marker.renderOrder = 1000;
      this.scene.add(marker);
      this.markers.set(handle, marker);
    }
    this.placeMarkers();
    this.updateCameraScale();
    return true;
  }

  /** 点中手柄则吸上平移 gizmo 并返回手柄名；没点中收起 gizmo 返回 null。 */
  handleClick(ndc: THREE.Vector2): IKHandle | null {
    if (!this.markers.size) return null;
    this.raycaster.setFromCamera(ndc, this.controls.camera as THREE.Camera);
    const hit = this.raycaster.intersectObjects([...this.markers.values()], false)[0];
    const handle = hit?.object.userData.ikHandle as IKHandle | undefined;
    // pointerdown also reaches this handler when the user grabs a gizmo axis. In that
    // case raycasting the marker can miss; detaching here aborts the drag before it starts.
    if (!handle) {
      if (this.controls.axis) return this.active;
      this.detach();
      return null;
    }
    this.active = handle;
    this.controls.attach(this.markers.get(handle)!);
    if (!this.helperAdded) { this.scene.add(this.controls.getHelper()); this.helperAdded = true; }
    this.markers.forEach((marker, key) => { (marker.material as THREE.MeshBasicMaterial).opacity = key === handle ? 1 : 0.45; });
    return handle;
  }

  /** 钉住/松开双脚：钉住时记录当前脚的世界位置。 */
  setFeetPinned(pinned: boolean) {
    this.pins = {};
    if (pinned && this.rig) for (const foot of feet) this.pins[foot] = ikHandleWorld(this.rig, foot);
  }
  get feetPinned() { return Boolean(this.pins.leftFoot || this.pins.rightFoot); }
  get activeHandle() { return this.active; }

  /** 姿势被别处改动（预设、撤销、FK）后，让手柄回到骨骼上。 */
  refresh() { this.placeMarkers(); }

  updateCameraScale() {
    const camera = this.controls.camera as THREE.PerspectiveCamera | undefined;
    if (!camera) return;
    this.markers.forEach(marker => marker.scale.setScalar(boneSphereWorldRadius(camera.position.distanceTo(marker.position)) * 1.3));
  }

  private placeMarkers(except?: IKHandle) {
    const rig = this.rig;
    if (!rig) return;
    this.markers.forEach((marker, handle) => { if (handle !== except) marker.position.copy(ikHandleWorld(rig, handle)); marker.updateMatrixWorld(true); });
  }

  private detach() {
    this.controls.detach();
    this.active = null;
    if (this.helperAdded) { this.scene.remove(this.controls.getHelper()); this.helperAdded = false; }
    this.markers.forEach(marker => { (marker.material as THREE.MeshBasicMaterial).opacity = 1; });
  }

  clear() {
    this.detach();
    const geometries = new Set<THREE.BufferGeometry>();
    this.markers.forEach(marker => { geometries.add(marker.geometry); (marker.material as THREE.Material).dispose(); marker.removeFromParent(); });
    geometries.forEach(geometry => geometry.dispose());
    this.markers.clear();
    this.rig = null;
    this.pins = {};
  }

  dispose() {
    this.clear();
    this.controls.dispose();
  }
}
