-- RUN: %dhall --parse %lang/tests/parser/success/unit/MergeAnnotationPrecedenceA.dhall | FileCheck %s

-- CHECK: {{merge x y : t a}}
