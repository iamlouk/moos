-- RUN: %dhall --parse %lang/tests/parser/success/unit/IntegerLitPositiveA.dhall | FileCheck %s

-- CHECK: {{10}}
