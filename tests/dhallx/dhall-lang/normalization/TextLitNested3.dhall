-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextLitNested3A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Text -> x}}
