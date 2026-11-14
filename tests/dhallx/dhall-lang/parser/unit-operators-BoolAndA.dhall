-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/BoolAndA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x && y}}
