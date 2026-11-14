-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/BoolNEA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x != y}}
