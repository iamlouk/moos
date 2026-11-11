-- RUN: %dhall --parse %lang/tests/parser/success/unit/IntegerLitNegativeA.dhall | FileCheck %s

-- CHECK: {{-10}}
