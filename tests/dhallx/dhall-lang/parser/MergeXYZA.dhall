-- RUN: %dhall --parse %lang/tests/parser/success/unit/MergeXYZA.dhall | FileCheck %s

-- CHECK: {{\(merge x y\) z}}
