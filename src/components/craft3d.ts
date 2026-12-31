import {
  AmbientLight,
  BoxGeometry,
  Color,
  ConeGeometry,
  CylinderGeometry,
  DirectionalLight,
  EdgesGeometry,
  ExtrudeGeometry,
  Group,
  LineBasicMaterial,
  LineSegments,
  Mesh,
  MeshLambertMaterial,
  PerspectiveCamera,
  Scene,
  Shape,
  SRGBColorSpace,
  WebGLRenderer,
  type BufferGeometry,
  type Material,
  type Object3D,
} from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { OMNI_SEATS, omniTurn, type DriveKind, type RoverClass } from "../lib/roverDrive";
import type { Vehicle } from "../lib/vehicle";

/**
 * What to draw beyond the vehicle kind. Copter: one entry per arm end (x right, y forward, outermost at 1; `coax` for a
 * stacked pair). Plane: the surface layout. Rover: its class and drive. `key` tells two shapes apart. Without a shape:
 * Quad X, conventional plane, a rover that steers its front wheels.
 */
export type CraftShape = {
  key: string;
  arms?: { x: number; y: number; coax: boolean }[];
  layout?: "conventional" | "wing" | "vtail";
  rover?: { cls: RoverClass; drive: DriveKind | null };
};
export type CraftViewCam = "rear" | "side" | "top";

export type CraftPose = {
  roll: number;
  pitch: number;
  yaw: number;
  /** How far the front wheels or the rudder are turned, degrees, positive to the right. */
  steer?: number;
};

const CYAN = 0x4fc3f7;
const AMBER = 0xffb74d;
const BODY = 0x1a1e24;
const IDLE_BODY = 0x3a414a;
const GREY = 0x6b7884;
const GHOST = 0xd7e3ea;
const DEG = Math.PI / 180;

function addPart(
  root: Group,
  geom: BufferGeometry,
  fill: Material,
  edge: Material,
  x: number,
  y: number,
  z: number,
  rx = 0,
  ry = 0,
  rz = 0,
  threshold = 1,
): Group {
  const wrap = new Group();
  wrap.position.set(x, y, z);
  wrap.rotation.set(rx, ry, rz);
  wrap.add(new Mesh(geom, fill));
  wrap.add(new LineSegments(new EdgesGeometry(geom, threshold), edge));
  root.add(wrap);
  return wrap;
}

function buildPlane(fill: Material, edge: Material, layout: CraftShape["layout"]): Group {
  const g = new Group();
  if (layout === "wing") {
    // Flying wing: a short pod, a swept wing in two halves, and winglets.
    addPart(g, new BoxGeometry(0.16, 0.1, 0.5), fill, edge, 0, 0, -0.06);
    addPart(g, new ConeGeometry(0.07, 0.2, 6), fill, edge, 0, 0, -0.41, -Math.PI / 2, 0, 0, 35);
    for (const side of [-1, 1]) {
      addPart(g, new BoxGeometry(0.86, 0.03, 0.34), fill, edge, side * 0.47, 0.01, 0.06, 0, side * -0.38, 0);
      addPart(g, new BoxGeometry(0.02, 0.14, 0.16), fill, edge, side * 0.86, 0.07, 0.3);
    }
    return g;
  }
  addPart(g, new BoxGeometry(0.16, 0.14, 1.02), fill, edge, 0, 0, 0.04);
  addPart(g, new ConeGeometry(0.08, 0.28, 6), fill, edge, 0, 0, -0.58, -Math.PI / 2, 0, 0, 35);
  addPart(g, new BoxGeometry(1.72, 0.03, 0.32), fill, edge, 0, 0.01, -0.04);
  if (layout === "vtail") {
    for (const side of [-1, 1]) addPart(g, new BoxGeometry(0.34, 0.02, 0.16), fill, edge, side * 0.15, 0.1, 0.48, 0, 0, side * 0.6);
    return g;
  }
  addPart(g, new BoxGeometry(0.5, 0.02, 0.16), fill, edge, 0, 0.02, 0.48);
  addPart(g, new BoxGeometry(0.025, 0.28, 0.2), fill, edge, 0, 0.16, 0.46);
  return g;
}

const QUAD_X = [-1, 1].flatMap((x) => [-1, 1].map((y) => ({ x: x * Math.SQRT1_2, y: y * Math.SQRT1_2, coax: false })));

function buildCopter(fill: Material, edge: Material, shape: CraftShape["arms"]): Group {
  const g = new Group();
  const arms = shape?.length ? shape : QUAD_X;
  const reach = 0.57;
  // Props shrink as arms crowd: neighbours must not overlap.
  const prop = Math.min(0.18, reach * Math.sin(Math.PI / arms.length) * 0.92);
  addPart(g, new BoxGeometry(0.32, 0.1, 0.36), fill, edge, 0, 0, 0);
  addPart(g, new ConeGeometry(0.07, 0.16, 6), fill, edge, 0, 0, -0.24, -Math.PI / 2, 0, 0, 35);
  for (const a of arms) {
    const px = a.x * reach;
    const pz = -a.y * reach;
    const len = Math.hypot(px, pz);
    addPart(g, new BoxGeometry(len, 0.035, 0.045), fill, edge, px / 2, 0, pz / 2, 0, Math.atan2(-pz, px));
    addPart(g, new CylinderGeometry(prop, prop, 0.012, 16), fill, edge, px, 0.06, pz, 0, 0, 0, 40);
    if (a.coax) addPart(g, new CylinderGeometry(prop, prop, 0.012, 16), fill, edge, px, -0.05, pz, 0, 0, 0, 40);
  }
  return g;
}

/** Parts of a rover that turn with the steering. */
const STEERED = "steered";

function buildRover(fill: Material, edge: Material, rover: CraftShape["rover"]): Group {
  const { cls, drive } = rover ?? { cls: "rover", drive: "steer" };
  // The craft turns about the centre of the view; the body sits a little above or below it.
  const outer = new Group();
  const g = new Group();
  outer.add(g);
  const steered = (part: Group) => {
    part.name = STEERED;
  };
  /** A wheel seen from above at x, z; `turn` in degrees clockwise. */
  const wheel = (x: number, y: number, z: number, r: number, turn = 0) =>
    addPart(g, new CylinderGeometry(r, r, r * 0.56, 16), fill, edge, x, y, z, 0, -turn * DEG, Math.PI / 2, 40);
  const seats = (drive && OMNI_SEATS[drive]) || null;
  const nose = (y: number, z: number, r = 0.06) => addPart(g, new ConeGeometry(r, 0.16, 6), fill, edge, 0, y, z, -Math.PI / 2, 0, 0, 35);
  if (cls === "boat") {
    const outline = new Shape();
    outline.moveTo(-0.24, -0.52);
    outline.lineTo(0.24, -0.52);
    outline.lineTo(0.26, 0.12);
    outline.quadraticCurveTo(0.2, 0.46, 0, 0.72);
    outline.quadraticCurveTo(-0.2, 0.46, -0.26, 0.12);
    outline.closePath();
    // The outline lies in x, y; turned about x its y points at the bow and its depth up.
    addPart(g, new ExtrudeGeometry(outline, { depth: 0.16, bevelEnabled: false, curveSegments: 6 }), fill, edge, 0, -0.08, 0, -Math.PI / 2, 0, 0, 30);
    if (seats) {
      for (const deg of seats) wheel(0.34 * Math.sin(deg * DEG), -0.12, -0.46 * Math.cos(deg * DEG), 0.08, omniTurn("omnix", deg));
    } else if (drive === "skid") {
      for (const x of [-0.15, 0.15]) addPart(g, new BoxGeometry(0.1, 0.22, 0.12), fill, edge, x, -0.04, 0.58);
    } else {
      // The rudder hangs from its front edge.
      const rudder = new BoxGeometry(0.025, 0.24, 0.18);
      rudder.translate(0, 0, 0.09);
      steered(addPart(g, rudder, fill, edge, 0, -0.08, 0.53));
    }
    if (drive === "sail") {
      addPart(g, new CylinderGeometry(0.014, 0.014, 0.82, 8), fill, edge, 0, 0.46, -0.16, 0, 0, 0, 40);
      const cloth = new Shape();
      cloth.moveTo(0, 0);
      cloth.lineTo(0.56, 0);
      cloth.lineTo(0, 0.68);
      cloth.closePath();
      // Turned about the mast so the sail runs aft, a little to one side as wind sets it.
      addPart(g, new ExtrudeGeometry(cloth, { depth: 0.01, bevelEnabled: false }), fill, edge, 0.01, 0.16, -0.15, 0, -Math.PI / 2 + 0.3, 0);
      g.position.y = -0.24;
    } else {
      addPart(g, new BoxGeometry(0.26, 0.14, 0.26), fill, edge, 0, 0.15, 0.08);
    }
    return outer;
  }
  if (cls === "balancebot") {
    addPart(g, new BoxGeometry(0.34, 0.66, 0.16), fill, edge, 0, 0.16, 0);
    nose(0.32, -0.16, 0.05);
    for (const x of [-0.27, 0.27]) wheel(x, -0.24, 0, 0.22);
    return outer;
  }
  if (seats) {
    addPart(g, new CylinderGeometry(0.34, 0.34, 0.12, 24), fill, edge, 0, 0, 0, 0, 0, 0, 40);
    nose(0.02, -0.42);
    for (const deg of seats) wheel(0.44 * Math.sin(deg * DEG), -0.05, -0.44 * Math.cos(deg * DEG), 0.13, omniTurn(drive!, deg));
    return outer;
  }
  addPart(g, new BoxGeometry(0.42, 0.14, 0.94), fill, edge, 0, 0.02, 0);
  addPart(g, new BoxGeometry(0.28, 0.1, 0.34), fill, edge, 0, 0.14, 0.12);
  nose(0.02, -0.55);
  if (drive === "skid") {
    for (const x of [-0.3, 0.3]) for (const z of [-0.32, 0, 0.32]) wheel(x, -0.06, z, 0.14);
  } else {
    for (const x of [-0.31, 0.31]) {
      steered(wheel(x, -0.06, -0.3, 0.16));
      wheel(x, -0.06, 0.3, 0.16);
    }
  }
  return outer;
}

function buildVehicle(vehicle: Vehicle, shape: CraftShape | null, fill: Material, edge: Material): Group {
  if (vehicle === "rover") return buildRover(fill, edge, shape?.rover);
  return vehicle === "plane" ? buildPlane(fill, edge, shape?.layout) : buildCopter(fill, edge, shape?.arms);
}

function makeFill(hex: number, opacity: number): MeshLambertMaterial {
  return new MeshLambertMaterial({
    color: hex,
    transparent: opacity < 1,
    opacity,
    depthWrite: opacity >= 1,
    polygonOffset: true,
    polygonOffsetFactor: 1,
    polygonOffsetUnits: 1,
  });
}

function makeEdge(hex: number, opacity: number): LineBasicMaterial {
  return new LineBasicMaterial({
    color: hex,
    transparent: opacity < 1,
    opacity,
    depthTest: true,
  });
}

function disposeTree(obj: Object3D) {
  obj.traverse((child) => {
    if (child instanceof Mesh || child instanceof LineSegments) {
      child.geometry.dispose();
    }
  });
}

function applyAtt(obj: Group, pose: CraftPose, cam: CraftViewCam) {
  obj.rotation.order = "YXZ";
  obj.rotation.x = pose.pitch * DEG;
  obj.rotation.z = -pose.roll * DEG;
  obj.rotation.y = cam === "top" ? -pose.yaw * DEG : 0;
  obj.traverse((part) => {
    if (part.name === STEERED) part.rotation.y = -(pose.steer ?? 0) * DEG;
  });
}

function snapCam(camera: PerspectiveCamera, controls: OrbitControls, cam: CraftViewCam) {
  const d = 2.55;
  camera.up.set(0, 1, 0);
  controls.target.set(0, 0, 0);
  if (cam === "side") camera.position.set(d, 0.08, 0);
  else if (cam === "top") camera.position.set(0, d, 0.0001);
  else camera.position.set(0, 0.32, d);
  controls.update();
}

function lookingDown(camera: PerspectiveCamera, controls: OrbitControls): boolean {
  const y = camera.position.y - controls.target.y;
  const dx = camera.position.x - controls.target.x;
  const dz = camera.position.z - controls.target.z;
  const len = Math.hypot(dx, y, dz) || 1;
  return y / len > 0.78;
}

export type CraftView = {
  setVehicle: (vehicle: Vehicle, shape?: CraftShape | null) => void;
  setCam: (cam: CraftViewCam) => void;
  setAlive: (on: boolean) => void;
  setGrounded: (on: boolean) => void;
  setPose: (act: CraftPose, tar: CraftPose) => void;
  resize: () => void;
  dispose: () => void;
};

export function createCraftView(
  canvas: HTMLCanvasElement,
  opts: { onBackdrop?: (down: boolean) => void } = {},
): CraftView {
  const renderer = new WebGLRenderer({
    canvas,
    antialias: true,
    alpha: true,
    powerPreference: "low-power",
  });
  renderer.outputColorSpace = SRGBColorSpace;
  renderer.setClearColor(new Color(0x000000), 0);
  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));

  const scene = new Scene();
  const camera = new PerspectiveCamera(36, 1, 0.1, 24);
  scene.add(new AmbientLight(0xffffff, 0.7));
  const key = new DirectionalLight(0xffffff, 1.15);
  key.position.set(0.6, 1.4, 1.2);
  scene.add(key);

  const actFill = makeFill(BODY, 1);
  const actEdge = makeEdge(CYAN, 1);
  const tarFill = makeFill(GHOST, 0.08);
  const tarEdge = makeEdge(GHOST, 0.72);

  const controls = new OrbitControls(camera, canvas);
  controls.enableDamping = false;
  controls.enablePan = false;
  controls.enableZoom = true;
  controls.minDistance = 1.35;
  controls.maxDistance = 5.2;
  controls.rotateSpeed = 0.72;
  controls.minPolarAngle = 0.06;
  controls.maxPolarAngle = Math.PI - 0.06;

  let vehicle: Vehicle = "plane";
  let cam: CraftViewCam = "rear";
  let alive = true;
  let grounded = false;
  let lastAct: CraftPose = { roll: 0, pitch: 0, yaw: 0 };
  let lastTar: CraftPose = { roll: 0, pitch: 0, yaw: 0 };
  let shape: CraftShape | null = null;
  let act = buildVehicle(vehicle, shape, actFill, actEdge);
  let tar = buildVehicle(vehicle, shape, tarFill, tarEdge);
  tar.scale.setScalar(1.03);
  scene.add(tar, act);
  snapCam(camera, controls, cam);

  function paintChrome() {
    actFill.color.setHex(alive ? BODY : IDLE_BODY);
    actEdge.color.setHex(!alive ? GREY : grounded ? AMBER : CYAN);
    tar.visible = alive;
  }

  function pose() {
    applyAtt(act, lastAct, cam);
    applyAtt(tar, lastTar, cam);
  }

  function paint() {
    renderer.render(scene, camera);
  }

  function backdrop() {
    opts.onBackdrop?.(lookingDown(camera, controls));
  }

  controls.addEventListener("change", () => {
    backdrop();
    paint();
  });
  backdrop();

  return {
    setVehicle(next, nextShape = null) {
      if (next === vehicle && (nextShape?.key ?? "") === (shape?.key ?? "")) return;
      vehicle = next;
      shape = nextShape;
      scene.remove(act, tar);
      disposeTree(act);
      disposeTree(tar);
      act = buildVehicle(vehicle, shape, actFill, actEdge);
      tar = buildVehicle(vehicle, shape, tarFill, tarEdge);
      tar.scale.setScalar(1.03);
      scene.add(tar, act);
      pose();
      paintChrome();
      paint();
    },
    setCam(next) {
      cam = next;
      snapCam(camera, controls, cam);
      pose();
      backdrop();
      paint();
    },
    setAlive(on) {
      if (alive === on) return;
      alive = on;
      paintChrome();
      paint();
    },
    setGrounded(on) {
      grounded = on;
      paintChrome();
      paint();
    },
    setPose(actPose, tarPose) {
      lastAct = actPose;
      lastTar = tarPose;
      pose();
      paint();
    },
    resize() {
      const w = canvas.clientWidth;
      const h = canvas.clientHeight;
      if (w < 2 || h < 2) return;
      renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
      renderer.setSize(w, h, false);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      paint();
    },
    dispose() {
      controls.dispose();
      scene.remove(act, tar);
      disposeTree(act);
      disposeTree(tar);
      actFill.dispose();
      actEdge.dispose();
      tarFill.dispose();
      tarEdge.dispose();
      renderer.dispose();
    },
  };
}
