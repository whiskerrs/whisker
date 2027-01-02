type Matrix = [number, number, number, number, number, number];

interface State {
  matrix: Matrix;
  fill: string;
  stroke: string;
  strokeWidth: number;
  cap: string;
  join: string;
  opacity: number;
}

const CAPS = ["butt", "round", "square"];
const JOINS = ["miter", "round", "bevel"];

/** A short text that reads back as the same 32-bit float. */
function text(value: number): string {
  for (const scale of [1e3, 1e5, 1e7]) {
    const short = Math.round(value * scale) / scale;
    if (Math.fround(short) === value) return String(short);
  }
  return String(value);
}

function multiply(l: Matrix, r: Matrix): Matrix {
  return [
    l[0] * r[0] + l[2] * r[1],
    l[1] * r[0] + l[3] * r[1],
    l[0] * r[2] + l[2] * r[3],
    l[1] * r[2] + l[3] * r[3],
    l[0] * r[4] + l[2] * r[5] + l[4],
    l[1] * r[4] + l[3] * r[5] + l[5],
  ].map(Math.fround) as Matrix;
}

/** Turns a display list in the format of `SPEC.md` into the content of an `<svg>`. */
export function render(bytes: Uint8Array): { viewBox: string; body: string } {
  if (bytes.length === 0) return { viewBox: "", body: "" };
  const data = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const isSupported = bytes.length >= 6 && data.getUint32(0) === 0x5753444c && bytes[4]! <= 1 && bytes[5] === 0;
  if (!isSupported) throw new Error("whisker-svg: not a display list of version 1");

  let at = 6;
  const float = () => {
    const value = data.getFloat32(at, true);
    at += 4;
    return value;
  };
  const floats = (count: number) => {
    let all = text(float());
    for (let i = 1; i < count; i++) all += ` ${text(float())}`;
    return all;
  };
  const color = () => {
    const value = data.getUint32(at);
    at += 4;
    return `#${value.toString(16).padStart(8, "0")}`;
  };

  let state: State = {
    matrix: [1, 0, 0, 1, 0, 0],
    fill: "#000000ff",
    stroke: "none",
    strokeWidth: 1,
    cap: "butt",
    join: "miter",
    opacity: 1,
  };
  const saved: State[] = [];
  let viewBox = "";
  let path = "";
  let body = "";

  const paint = (fill: boolean, stroke: boolean) => {
    if (!path) return;
    body += `<path d="${path}" fill="${fill ? state.fill : "none"}" stroke="${stroke ? state.stroke : "none"}"`;
    if (stroke) {
      body += ` stroke-width="${text(state.strokeWidth)}" stroke-linecap="${state.cap}" stroke-linejoin="${state.join}"`;
    }
    const matrix = state.matrix.map(text).join(" ");
    if (matrix !== "1 0 0 1 0 0") body += ` transform="matrix(${matrix})"`;
    if (state.opacity < 1) body += ` opacity="${text(state.opacity)}"`;
    body += "/>";
  };

  for (;;) {
    const op = data.getUint8(at++);
    switch (op) {
      case 0xff:
        return { viewBox, body };
      case 0x01:
        saved.push({ ...state });
        break;
      case 0x02:
        state = saved.pop() ?? state;
        break;
      case 0x03:
        state.matrix = multiply(state.matrix, [float(), float(), float(), float(), float(), float()]);
        break;
      case 0x04:
        viewBox = floats(4);
        break;
      case 0x10:
        state.fill = color();
        break;
      case 0x11:
        state.stroke = color();
        break;
      case 0x12:
        state.strokeWidth = float();
        break;
      case 0x13:
        state.opacity = Math.min(Math.max(float(), 0), 1);
        break;
      case 0x14:
        state.fill = "currentColor";
        break;
      case 0x15:
        state.stroke = "currentColor";
        break;
      case 0x16:
        state.cap = CAPS[data.getUint8(at++)] ?? "butt";
        break;
      case 0x17:
        state.join = JOINS[data.getUint8(at++)] ?? "miter";
        break;
      case 0x20:
        path = "";
        break;
      case 0x21:
        path += `M${floats(2)}`;
        break;
      case 0x22:
        path += `L${floats(2)}`;
        break;
      case 0x23:
        path += `Q${floats(4)}`;
        break;
      case 0x24:
        path += `C${floats(6)}`;
        break;
      case 0x25:
        path += "Z";
        break;
      case 0x30:
        paint(true, false);
        break;
      case 0x32:
        paint(false, true);
        break;
      case 0x33:
        paint(true, true);
        break;
      default:
        throw new Error(`whisker-svg: unknown opcode ${op}`);
    }
  }
}
