-- RUN: %dhall --check %lang/tests/type-inference/success/unit/time/TimeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
