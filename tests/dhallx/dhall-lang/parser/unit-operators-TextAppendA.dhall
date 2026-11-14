-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/TextAppendA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x \+\+ y}}
