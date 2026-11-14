-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/BoolEQA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x == y}}
