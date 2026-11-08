-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IntegerLiteralA.dhall | FileCheck %s

-- CHECK: {{Integer}}
