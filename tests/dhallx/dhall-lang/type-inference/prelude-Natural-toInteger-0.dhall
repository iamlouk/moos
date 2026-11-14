-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Natural/toInteger/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Integer}}
