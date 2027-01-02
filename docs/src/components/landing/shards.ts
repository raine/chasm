/**
 * How a rock comes apart. The physics swaps a rock for its pieces at once, and
 * puts them where they fit between the walls. Here the rock is cut into chunks
 * that fill it as it was drawn, one for each piece. Each chunk sinks in between
 * the walls, which the rock was too wide for, moves over to its piece and wears
 * down to the shape of a stone on the way.
 */
import { GRAVITY, radius, type Point, type Stone } from './tumble';

type Vec = [x: number, y: number, z: number];
interface Face { points: Vec[]; raw: boolean }
interface Shard {
  since: number;
  /** The rock that it was part of, which the chunks go on falling with until they part. */
  rock: { x: number; y: number; z: number; vx: number; vy: number; glow: number; light: number };
  /** From the middle of the rock to the middle of the chunk. */
  off: Point;
  turn: number;
  /** As it breaks off and as the stone that it becomes, both around its middle and before its turn. */
  faces: { from: Vec[]; to: Vec[]; raw: boolean }[];
  /** Its outline, in the same two shapes. */
  rim: { from: Vec; to: Vec }[];
  /** How far it was from where it fits as it broke off. */
  stuck: Point;
  /** It broke off from one that was between the walls already. */
  inside: boolean;
}
/** How a stone is drawn. */
export interface Look { z: number; glow: number; light: number }
export interface Pose extends Look { x: number; y: number; turn: number; worn: number; inside: boolean }
export type Draw = (points: Vec[], glow: number) => void;

/** Seconds until the chunks are where their pieces are, and when they begin and end to change their shape. */
const PARTS = 0.3;
const WEARS = [0.1, 0.34];
/** Seconds until they are between the walls. */
const SINKS = 0.12;

const clamp = (v: number) => Math.max(0, Math.min(1, v));
const ease = (v: number) => clamp(v) ** 2 * (3 - 2 * clamp(v));
const mix = (a: number, b: number, t: number) => a + (b - a) * t;
const spun = (x: number, y: number, turn: number): Point => [x * Math.cos(turn) - y * Math.sin(turn), x * Math.sin(turn) + y * Math.cos(turn)];

/** The part of a shape where `nx`, `ny` reaches no further than `far`, and the edge that the cut leaves. */
function clip<P extends number[]>(points: P[], nx: number, ny: number, far: number) {
  const kept: P[] = [];
  const edge: P[] = [];
  points.forEach((a, i) => {
    const b = points[(i + 1) % points.length];
    const [da, db] = [a[0] * nx + a[1] * ny - far, b[0] * nx + b[1] * ny - far];
    if (da <= 0) kept.push(a);
    if (da <= 0 === db <= 0) return;
    const at = a.map((v, k) => mix(v, b[k], da / (da - db))) as P;
    kept.push(at);
    edge.push(at);
  });
  return { kept, edge };
}

const cross = (o: number[], a: number[], b: number[]) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
const area = (line: Point[]) => line.reduce((sum, a, i) => sum + cross([0, 0], a, line[(i + 1) % line.length]), 0) / 2;

function hull(points: number[][]): Point[] {
  const sorted = points.map(([x, y]): Point => [x, y]).sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const half = (list: Point[]) => {
    const line: Point[] = [];
    for (const p of list) {
      while (line.length > 1 && cross(line.at(-2)!, line.at(-1)!, p) <= 1e-6) line.pop();
      line.push(p);
    }
    return line.slice(0, -1);
  };
  return [...half(sorted), ...half(sorted.reverse())];
}

/** How far an outline around the origin reaches towards `x`, `y`, in lengths of that. */
function reach(line: Point[], x: number, y: number) {
  let far = Infinity;
  line.forEach((a, i) => {
    const b = line[(i + 1) % line.length];
    const [nx, ny] = [b[1] - a[1], a[0] - b[0]];
    const towards = x * nx + y * ny;
    if (towards > 1e-9) far = Math.min(far, (a[0] * nx + a[1] * ny) / towards);
  });
  return far;
}

/** The direction in which an outline is longest, or `other` if it is about as wide as long. */
function longest(line: Point[], other: number) {
  const wide = (angle: number) => {
    const along = line.map(([x, y]) => x * Math.cos(angle) + y * Math.sin(angle));
    return Math.max(...along) - Math.min(...along);
  };
  const angles = Array.from({ length: 12 }, (_, i) => (i / 12) * Math.PI);
  const best = angles.reduce((a, b) => (wide(b) > wide(a) ? b : a));
  return wide(best) > wide(best + Math.PI / 2) * 1.2 ? best : other;
}

/** Adds corners to edges that run far around the origin, so that they can bend around it. */
const bendable = (points: Vec[]) =>
  points.flatMap((a, i) => {
    const b = points[(i + 1) % points.length];
    const turn = Math.abs(Math.atan2(a[0] * b[1] - a[1] * b[0], a[0] * b[0] + a[1] * b[1]));
    const count = Math.ceil(turn / 0.7) || 1;
    return Array.from({ length: count }, (_, n) => a.map((v, k) => mix(v, b[k], n / count)) as Vec);
  });

/**
 * `stone` has the facets of a stone with a radius of 1, and `look` says how one
 * is drawn that is whole, be it a rock over the rims or `inside`. `lane` is from
 * wall to wall at a height where `x` is, and `ground` how far down it goes there.
 */
export function shards(stone: Vec[][], look: (s: Stone, inside: boolean) => Look, lane: (x: number, y: number) => Point, ground: (x: number) => number) {
  const outline = hull(stone.flat());
  const broken = new Map<Stone, Shard>();
  /** All that ever broke off, which stay between the walls. */
  const pieces = new WeakSet<Stone>();

  /** How high a stone with a radius of 1 is at a place. */
  function rise(x: number, y: number) {
    for (const [a, b, c] of stone) {
      const all = cross(a, b, c);
      const [u, v, w] = [cross([x, y], b, c) / all, cross([x, y], c, a) / all, cross([x, y], a, b) / all];
      if (Math.min(u, v, w) > -1e-6) return a[2] * u + b[2] * v + c[2] * w;
    }
    return 0;
  }

  /** How far a chunk at a place has to move to fit between the walls, or to stick out as far on both sides. */
  function fit(s: Stone, { rim }: Shard, x: number, y: number, turn: number, worn: number): Point {
    const line = rim.map(({ from, to }) => spun(mix(from[0], to[0], worn), mix(from[1], to[1], worn), turn));
    const up = Math.min(0, ...line.map(([px, py]) => ground(x + px) - y - py));
    let [least, most] = [-Infinity, Infinity];
    for (const [px, py] of line) {
      const [low, high] = lane(s.x, y + up + py);
      least = Math.max(least, low - x - px);
      most = Math.min(most, high - x - px);
    }
    return [least > most ? (least + most) / 2 : Math.max(least, Math.min(most, 0)), up];
  }

  function pose(s: Stone, now: number): Pose {
    const whole = look(s, pieces.has(s));
    const shard = broken.get(s);
    if (!shard) return { ...whole, x: s.x, y: s.y, turn: s.turn, worn: 1, inside: pieces.has(s) };
    const { rock, off } = shard;
    const t = Math.max(0, now - shard.since) / 1000;
    const part = ease(t / PARTS);
    const sunk = ease(t / SINKS);
    const worn = ease((t - WEARS[0]) / (WEARS[1] - WEARS[0]));
    const turn = mix(shard.turn, s.turn, part);
    const x = mix(rock.x + rock.vx * 0.5 * t + off[0], s.x, part);
    const y = mix(rock.y + rock.vy * 0.62 * t + (GRAVITY / 2) * t * t + off[1], s.y, part);
    const [across, up] = fit(s, shard, x, y, turn, worn);
    return {
      x: x + across - shard.stuck[0] * (1 - sunk),
      y: y + up - shard.stuck[1] * (1 - sunk),
      z: mix(rock.z, whole.z, sunk),
      turn,
      glow: mix(rock.glow, whole.glow, part),
      light: mix(rock.light, whole.light, part),
      worn,
      inside: shard.inside || t >= SINKS,
    };
  }

  /** The facets of a stone as it is drawn, around its middle. */
  function facets(s: Stone, { turn, worn }: Pose): Face[] {
    const size = radius(s);
    const turned = ([x, y, z]: Vec): Vec => [...spun(x, y, turn), z];
    const shard = broken.get(s);
    if (!shard) return stone.map((points) => ({ points: points.map(([x, y, z]) => turned([x * size, y * size, z * size])), raw: false }));
    return shard.faces.map(({ from, to, raw }) => ({ points: from.map((p, i) => turned(p.map((v, k) => mix(v, to[i][k], worn)) as Vec)), raw }));
  }

  return {
    pose,
    has: (s: Stone) => broken.has(s),
    /** Whether a stone broke off from a rock. */
    isPiece: (s: Stone) => pieces.has(s),
    /** Cuts a rock into its pieces. */
    split(rock: Stone, parts: Stone[], now: number) {
      const was = pose(rock, now);
      // The light stays whole, or the walls would go dark at once.
      const bright = parts.reduce((a, b) => ((b.grains ?? 1) > (a.grains ?? 1) ? b : a));

      /** Cuts what is left across its length, or `angle`, until there is a chunk for each piece. */
      const cut = (group: Stone[], faces: Face[], around: Point[], angle: number) => {
        if (group.length === 1) return keep(group[0], faces, around);
        const across = longest(around, angle) + (Math.random() - 0.5) * 0.7;
        const [nx, ny] = [Math.cos(across), Math.sin(across)];
        const sorted = [...group].sort((a, b) => (a.x - b.x) * nx + (a.y - b.y) * ny);
        const groups = [sorted.slice(0, group.length >> 1), sorted.slice(group.length >> 1)];
        const [less, more] = groups.map((g) => g.reduce((sum, p) => sum + (p.grains ?? 1), 0));
        const goal = (area(around) * less) / (less + more);
        const along = around.map(([x, y]) => x * nx + y * ny);
        let [low, high] = [Math.min(...along), Math.max(...along)];
        for (let i = 0; i < 16; i++) {
          const middle = (low + high) / 2;
          if (area(clip(around, nx, ny, middle).kept) < goal) low = middle;
          else high = middle;
        }
        groups.forEach((g, n) => {
          const side = n ? -1 : 1;
          const inside: Face[] = [];
          for (const { points, raw } of faces) {
            const { kept, edge } = clip(points, nx * side, ny * side, low * side);
            if (kept.length > 2) inside.push({ points: kept, raw });
            if (edge.length !== 2) continue;
            const [a, b] = edge;
            // From the surface down into the rock.
            if (Math.hypot(a[0] - b[0], a[1] - b[1]) > 0.01) inside.push({ points: [a, b, [b[0], b[1], 0], [a[0], a[1], 0]], raw: true });
          }
          cut(g, inside, clip(around, nx * side, ny * side, low * side).kept, across + Math.PI / 2);
        });
      };

      const keep = (piece: Stone, faces: Face[], around: Point[]) => {
        const off = [0, 1].map((k) => around.reduce((sum, p) => sum + p[k], 0) / around.length) as Point;
        const own = around.map(([x, y]) => spun(x - off[0], y - off[1], -piece.turn));
        const size = radius(piece);
        // As far out in the stone as it is in the chunk.
        const wear = ([x, y]: Vec): Vec => {
          if (Math.hypot(x, y) < 1e-6) return [0, 0, rise(0, 0) * size];
          const far = reach(outline, x, y) / Math.max(1, reach(own, x, y));
          return [x * far * size, y * far * size, rise(x * far, y * far) * size];
        };
        const shard: Shard = {
          since: now,
          rock: { x: was.x, y: was.y, z: was.z, vx: rock.vx, vy: rock.vy, glow: was.glow, light: piece === bright ? was.light : 0 },
          off,
          turn: piece.turn,
          faces: faces.map(({ points, raw }) => {
            const from = bendable(points.map(([x, y, z]): Vec => [...spun(x - off[0], y - off[1], -piece.turn), z]));
            return { from, to: from.map(wear), raw };
          }),
          rim: bendable(own.map(([x, y]): Vec => [x, y, 0])).map((from) => ({ from, to: wear(from) })),
          stuck: [0, 0],
          inside: was.inside,
        };
        shard.stuck = fit(piece, shard, was.x + off[0], was.y + off[1], piece.turn, 0);
        broken.set(piece, shard);
        pieces.add(piece);
      };

      const faces = facets(rock, was);
      const [first, last] = [...parts].sort((a, b) => a.y - b.y).filter((_, i, list) => !i || i === list.length - 1);
      if (last) cut(parts, faces, hull(faces.flatMap((f) => f.points)), Math.atan2(last.y - first.y, last.x - first.x));
      broken.delete(rock);
    },
    /** Forgets the chunks that have become stones. */
    settle(now: number) {
      for (const [s, { since }] of broken) if (now - since > WEARS[1] * 1000) broken.delete(s);
    },
    draw(s: Stone, now: number, facet: Draw) {
      const at = pose(s, now);
      for (const { points, raw } of facets(s, at)) {
        // Where it broke, it glows from the inside.
        facet(points.map(([x, y, z]): Vec => [at.x + x, at.y + y, at.z + z]), at.glow + (raw ? 0.6 * (1 - at.worn) : 0));
      }
    },
  };
}
