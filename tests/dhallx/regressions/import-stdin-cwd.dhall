-- Regression: imports from stdin resolve relative to the CWD, not `<stdin>`
-- RUN: printf './data/leaf.dhall' | %dhall --normalize | FileCheck %s
-- CHECK: 42
42
