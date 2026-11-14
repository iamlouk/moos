-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeOneWithAnnotation1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(y : Bool\) -> Bool}}
