-- RUN: %dhall --parse %lang/tests/parser/success/unit/QuotedTrueA.dhall | FileCheck %s

-- CHECK: {{True}}
