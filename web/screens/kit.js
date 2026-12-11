import * as THREE from '../vendor/three.module.min.js';
import { GLSL_COMMON, FS_VERT, fullscreenTriangle } from '../gl/common.js';

// Shared pieces for the screen-only scenes: an orthographic stage where y runs -1..1 and x runs
// -aspect..aspect, a full-screen picture material, and GLSL helpers. Everything is built once;
// per frame only uniform values change.

export const GLSL_SCREEN = /* glsl */ `
${GLSL_COMMON}
uniform vec2 uRes;
uniform float uTime, uSeed;
// Interleaved gradient noise: a fixed per-pixel jitter for ray steps (no frame-to-frame crawl).
float ign(vec2 p){ return fract(52.9829189 * fract(dot(p, vec2(.06711056, .00583715)))); }
// Stage coordinates of this pixel: y -1..1, x -aspect..aspect.
vec2 stagePos(){ return (gl_FragCoord.xy / uRes * 2. - 1.) * vec2(uRes.x / uRes.y, 1.); }
`;

export function createStage(seed = 0) {
  const scene = new THREE.Scene();
  const camera = new THREE.OrthographicCamera(-1, 1, 1, -1, -10, 10);
  const common = {
    uRes: { value: new THREE.Vector2(1, 1) },
    uTime: { value: 0 },
    uSeed: { value: (seed % 97) * 13.7 },
    uPx: { value: 1 },           // buffer pixels per 1080p pixel, for point sizes
  };
  return {
    scene, camera, common,
    setSize(w, h) {
      const a = w / h;
      camera.left = -a; camera.right = a; camera.top = 1; camera.bottom = -1;
      camera.updateProjectionMatrix();
      common.uRes.value.set(w, h);
      common.uPx.value = h / 1080;
    },
    dispose() {
      const shared = fullscreenTriangle();
      scene.traverse((o) => { if (o.geometry !== shared) o.geometry?.dispose(); o.material?.dispose(); });
    },
  };
}

// A full-screen picture drawn first (behind any meshes or points).
export function backdrop(stage, fragmentShader, uniforms = {}) {
  const mat = new THREE.ShaderMaterial({
    uniforms: { ...stage.common, ...uniforms },
    vertexShader: FS_VERT, fragmentShader,
    depthTest: false, depthWrite: false,
  });
  const mesh = new THREE.Mesh(fullscreenTriangle(), mat);
  mesh.frustumCulled = false;
  mesh.renderOrder = -10;
  stage.scene.add(mesh);
  return mesh;
}

export function seeded(seed) {
  let s = (seed * 2654435761 + 12345) >>> 0;
  return () => {
    s = (s + 0x6d2b79f5) | 0;
    let t = Math.imul(s ^ (s >>> 15), 1 | s);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export { THREE };
