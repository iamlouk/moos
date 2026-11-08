-- RUN: %dhall --parse %lang/tests/parser/success/unit/QuotedVariableA.dhall | FileCheck %s

-- CHECK: {{x\+y}}
