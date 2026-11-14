-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/NaturalPlusA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x \+ y}}
