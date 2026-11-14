-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/NaturalTimesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x \* y}}
