-- RUN: %dhall --normalize < %s | FileCheck %s
-- the `as Text` postfix is accepted on a `text:` URL (it is the default there)
-- CHECK: "Hello, world!
text:./data/example.txt as Text
