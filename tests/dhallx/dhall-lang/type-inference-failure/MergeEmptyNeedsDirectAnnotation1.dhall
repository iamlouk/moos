-- RUN: not %dhall --check %lang/tests/type-inference/failure/unit/MergeEmptyNeedsDirectAnnotation1.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
