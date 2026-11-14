-- RUN: %dhall --parse %lang/tests/parser/success/text/unicodeBracedA.dhall | FileCheck %s

-- CHECK: {{"Āက𐀀􀀀"}}
