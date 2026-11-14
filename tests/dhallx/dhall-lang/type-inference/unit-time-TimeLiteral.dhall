-- RUN: %dhall --check %lang/tests/type-inference/success/unit/time/TimeLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Time}}
