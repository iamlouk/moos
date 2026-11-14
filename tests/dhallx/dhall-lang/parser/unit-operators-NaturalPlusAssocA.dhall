-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/NaturalPlusAssocA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{w \+ x \+ y \+ z}}
