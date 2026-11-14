-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IntegerLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Integer}}
