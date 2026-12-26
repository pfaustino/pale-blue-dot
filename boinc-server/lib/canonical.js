"use strict";

const crypto = require("crypto");

function canonicalStringify(value) {
  if (value === null || typeof value !== "object") {
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    return "[" + value.map(canonicalStringify).join(",") + "]";
  }
  const keys = Object.keys(value).sort();
  return (
    "{" +
    keys.map((k) => JSON.stringify(k) + ":" + canonicalStringify(value[k])).join(",") +
    "}"
  );
}

function sha256Hex(text) {
  return crypto.createHash("sha256").update(String(text), "utf8").digest("hex");
}

function hashResult(output) {
  const clone = { ...output };
  delete clone.sha256;
  return sha256Hex(canonicalStringify(clone));
}

module.exports = { canonicalStringify, sha256Hex, hashResult };
