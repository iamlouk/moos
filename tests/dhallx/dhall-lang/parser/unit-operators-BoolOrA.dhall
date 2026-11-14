-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/BoolOrA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x \|\| y}}
