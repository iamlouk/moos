-- RUN: %dhall --parse %lang/tests/parser/success/unit/NaturalLitA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{42}}
