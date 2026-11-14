-- RUN: %dhall --parse %lang/tests/parser/success/unit/MergeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{merge x y}}
