"use strict";

/**
 * Deterministic quantization used before SHA-256.
 * GPU FP32 values are rounded to milli-units so duplicate GPU runs and
 * GPU-vs-CPU reference checks hash the same integer field.
 */
function quantizeMilli(value) {
  return Math.round(Number(value) * 1000);
}

function dequantizeMilli(milli) {
  return Number(milli) / 1000;
}

function quantizeField(fp32Values) {
  const out = new Int32Array(fp32Values.length);
  for (let i = 0; i < fp32Values.length; i++) {
    out[i] = quantizeMilli(fp32Values[i]);
  }
  return out;
}

module.exports = { quantizeMilli, dequantizeMilli, quantizeField };
