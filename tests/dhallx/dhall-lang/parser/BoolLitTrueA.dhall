-- RUN: %dhall --parse %lang/tests/parser/success/unit/BoolLitTrueA.dhall | FileCheck %s

-- CHECK: {{True}}
