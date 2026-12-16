-- RUN: %dhall --parse %lang/tests/parser/success/unit/IntegerLitPositiveA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\+10}}
