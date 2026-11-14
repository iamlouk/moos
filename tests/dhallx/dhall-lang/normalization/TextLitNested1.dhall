-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextLitNested1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Text -> x}}
