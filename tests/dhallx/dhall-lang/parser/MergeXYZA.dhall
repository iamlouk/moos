-- RUN: %dhall --parse %lang/tests/parser/success/unit/MergeXYZA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\(merge x y\) z}}
