-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextLitNested2A.dhall | FileCheck %s

-- CHECK: {{\\x : Text -> x}}
