/** Deterministic demo hashes. These are labels for the prototype, not real SHA-256. */
export function demoDigest(seed: string): string {
  return `sha256:${hexFromSeed(seed, 64)}`
}

export function demoResultHash(seed: string): string {
  return hexFromSeed(seed, 64)
}

function hexFromSeed(seed: string, length: number): string {
  let h1 = 0x811c9dc5
  let h2 = 0x01000193
  for (let i = 0; i < seed.length; i += 1) {
    const c = seed.charCodeAt(i)
    h1 ^= c
    h1 = Math.imul(h1, 0x01000193)
    h2 ^= c + i
    h2 = Math.imul(h2, 0x811c9dc5)
  }
  let out = ''
  let a = h1 >>> 0
  let b = h2 >>> 0
  while (out.length < length) {
    a = Math.imul(a ^ (a >>> 16), 0x7feb352d) >>> 0
    b = Math.imul(b ^ (b >>> 15), 0x846ca68b) >>> 0
    out += (a >>> 0).toString(16).padStart(8, '0')
    out += (b >>> 0).toString(16).padStart(8, '0')
  }
  return out.slice(0, length)
}
