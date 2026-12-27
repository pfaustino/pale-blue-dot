"use strict";

const fs = require("fs");
const path = require("path");

let project = null;

function loadProject(next) {
  if (!next || !Array.isArray(next.causes) || !next.causes.length) {
    throw new Error("BOINC project manifest has no research causes");
  }
  project = next;
  return project;
}

function loadProjectFile(file) {
  return loadProject(JSON.parse(fs.readFileSync(file, "utf8")));
}

function currentProject() {
  return project;
}

function causes() {
  return project ? project.causes : [];
}

function defaultCauseId() {
  return (project && project.defaultCause) || (causes()[0] && causes()[0].id) || "";
}

function aliases() {
  return (project && project.aliases) || {};
}

function rolloverOrder() {
  return (project && project.rolloverOrder) || causes().map((cause) => cause.id);
}

function causeById(id) {
  const list = causes();
  return list.find((cause) => cause.id === id) || list[0] || null;
}

function catalogFor(causeId) {
  if (!project || !project.catalogs) return null;
  return project.catalogs[causeId] || null;
}

function shaders() {
  return (project && project.shaders) || [];
}

function shaderById(id) {
  return shaders().find((shader) => shader.id === id) || null;
}

module.exports = {
  loadProject,
  loadProjectFile,
  currentProject,
  causes,
  defaultCauseId,
  aliases,
  rolloverOrder,
  causeById,
  catalogFor,
  shaders,
  shaderById,
};
