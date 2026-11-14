-- RUN: %dhall --check %lang/tests/type-inference/success/unit/time/DateA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
