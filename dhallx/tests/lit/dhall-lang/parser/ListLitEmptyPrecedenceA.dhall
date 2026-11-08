-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitEmptyPrecedenceA.dhall | FileCheck %s

-- CHECK: {{\[\] : List List T U}}
