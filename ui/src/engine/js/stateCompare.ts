// Saved device states compared by value. A state can hold numbers, bigints (Rhai i64), typed arrays, maps and nested objects.
// JSON throws on a bigint and writes NaN and Infinity as the same null, so the comparison walks the values itself.

/** A copy that later changes of the device do not reach. Functions are kept as they are. */
export function copyState(v: unknown, seen = new Map<object, unknown>()): unknown {
  if (v === null || typeof v !== 'object') return v;
  const known = seen.get(v);
  if (known) return known;
  if (ArrayBuffer.isView(v)) return v instanceof DataView ? new DataView(v.buffer.slice(v.byteOffset, v.byteOffset + v.byteLength)) : (v as Float64Array).slice();
  if (v instanceof ArrayBuffer) return v.slice(0);
  if (Array.isArray(v)) {
    const o: unknown[] = [];
    seen.set(v, o);
    for (const x of v) o.push(copyState(x, seen));
    return o;
  }
  if (v instanceof Map) {
    const o = new Map<unknown, unknown>();
    seen.set(v, o);
    for (const [k, x] of v) o.set(copyState(k, seen), copyState(x, seen));
    return o;
  }
  if (v instanceof Set) {
    const o = new Set<unknown>();
    seen.set(v, o);
    for (const x of v) o.add(copyState(x, seen));
    return o;
  }
  const o: Record<string, unknown> = {};
  seen.set(v, o);
  for (const [k, x] of Object.entries(v)) o[k] = copyState(x, seen);
  return o;
}

/** engine.rs unmoved: a value of the operating point that a further round left where it was, but for rounding */
export const unmoved = (a: number, b: number) => a === b || (a !== a && b !== b) || Math.abs(a - b) <= 1e-9 + 1e-6 * Math.max(Math.abs(a), Math.abs(b));
const equal = (a: number, b: number) => a === b || (a !== a && b !== b);

/** Equal by value: NaN equals NaN, 0 equals -0, a bigint equals only a bigint. With `num` = unmoved, numbers may differ by
 *  rounding (an ADC saves the voltage it sampled). */
export function sameState(a: unknown, b: unknown, num: (a: number, b: number) => boolean = equal, seen = new Map<object, object>()): boolean {
  if (a === b) return true;
  if (typeof a === 'number' && typeof b === 'number') return num(a, b);
  if (a === null || b === null || typeof a !== 'object' || typeof b !== 'object') return false;
  if (seen.get(a) === b) return true;
  seen.set(a, b);
  if (ArrayBuffer.isView(a) || ArrayBuffer.isView(b)) {
    if (!ArrayBuffer.isView(a) || !ArrayBuffer.isView(b) || a.constructor !== b.constructor) return false;
    if (a instanceof DataView || b instanceof DataView) return sameState(new Uint8Array(a.buffer, a.byteOffset, a.byteLength), new Uint8Array(b.buffer, b.byteOffset, b.byteLength), num, seen);
    const x = a as unknown as ArrayLike<unknown>, y = b as unknown as ArrayLike<unknown>;
    if (x.length !== y.length) return false;
    for (let k = 0; k < x.length; k++) if (!sameState(x[k], y[k], num, seen)) return false;
    return true;
  }
  if (a instanceof ArrayBuffer || b instanceof ArrayBuffer) return a instanceof ArrayBuffer && b instanceof ArrayBuffer && sameState(new Uint8Array(a), new Uint8Array(b), num, seen);
  if (Array.isArray(a) || Array.isArray(b)) return Array.isArray(a) && Array.isArray(b) && a.length === b.length && a.every((x, k) => sameState(x, b[k], num, seen));
  if (a instanceof Map || b instanceof Map) {
    if (!(a instanceof Map) || !(b instanceof Map) || a.size !== b.size) return false;
    const y = [...b];
    return [...a].every(([k, x], n) => sameState(k, y[n][0], num, seen) && sameState(x, y[n][1], num, seen));
  }
  if (a instanceof Set || b instanceof Set) return a instanceof Set && b instanceof Set && sameState([...a], [...b], num, seen);
  const x = a as Record<string, unknown>, y = b as Record<string, unknown>, k = Object.keys(x);
  return k.length === Object.keys(y).length && k.every(n => n in y && sameState(x[n], y[n], num, seen));
}
