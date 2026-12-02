// 标准人体白模：MPFB 2.0.18（MakeHuman）CC0 素材导出的男女基础人体，game_engine 骨架（含手指）。
// 由 scripts/mpfb_export_humans.py 生成；只打包导出的素材，不含 MPFB 的 GPL 代码。
// 模型约 0.75 MB，点选时才加载（Vite 把 GLB 作为独立资源输出，不进 JS 包）。
// 身高/体型/写实或动漫比例不在这里定，放入后在骨骼摆姿里「套用体型」烘焙。
import * as THREE from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";

export const standardHumans = {
  male: { label: "标准男性", url: () => new URL("./assets/mpfb-male.glb", import.meta.url).href },
  female: { label: "标准女性", url: () => new URL("./assets/mpfb-female.glb", import.meta.url).href },
} as const;
export type StandardHumanId = keyof typeof standardHumans;

export const standardHumanSource = "MPFB 2.0.18 / MakeHuman（CC0 1.0）";

/** 加载一个标准人体；返回的根节点缩放为 1、脚底在 y=0、面朝 +Z、角色左侧为 +X。 */
export async function loadStandardHuman(id: StandardHumanId, load: (url: string) => Promise<{ scene: THREE.Object3D }> = url => new GLTFLoader().loadAsync(url)) {
  const { scene } = await load(standardHumans[id].url());
  const material = new THREE.MeshStandardMaterial({ color: "#c7ced4", roughness: 0.8, metalness: 0 });
  scene.traverse(node => {
    const mesh = node as THREE.Mesh;
    if (!mesh.isMesh) return;
    (Array.isArray(mesh.material) ? mesh.material : [mesh.material]).forEach(item => item?.dispose());
    mesh.material = material;
    // 摆姿后蒙皮顶点会超出绑定时的包围球，关掉视锥剔除免得人物在画面边缘消失。
    mesh.frustumCulled = false;
  });
  scene.name = standardHumans[id].label;
  scene.userData.standardHuman = { id, source: standardHumanSource };
  return scene;
}
