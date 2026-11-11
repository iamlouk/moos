-- RUN: %dhall --parse %lang/tests/parser/success/unit/AnnotationA.dhall | FileCheck %s

-- CHECK: {{\(x : T\)}}
