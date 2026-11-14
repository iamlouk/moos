-- RUN: %dhall --parse %lang/tests/parser/success/unit/IntegerLitNegativeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{-10}}
