-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordTypeTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Kind}}
