-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"s"}}
