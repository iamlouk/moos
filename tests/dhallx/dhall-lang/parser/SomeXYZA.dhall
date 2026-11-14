-- RUN: %dhall --parse %lang/tests/parser/success/unit/SomeXYZA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Some x y z}}
