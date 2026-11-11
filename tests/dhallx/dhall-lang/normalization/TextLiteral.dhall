-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextLiteralA.dhall | FileCheck %s

-- CHECK: {{"s"}}
