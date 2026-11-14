-- RUN: %dhall --check %lang/tests/type-inference/success/unit/time/DateLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Date}}
