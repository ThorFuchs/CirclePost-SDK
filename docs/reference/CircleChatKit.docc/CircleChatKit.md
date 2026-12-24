# ``CircleChatKit``

The logic of a chat app without its interface: formation over a carrier, messages, history.

## Overview

The product is called `CirclePostChat` and the module `CircleChatKit`. The demo app for iOS uses it. Take it as an example or as a start, not as a finished product.

``ChatDevice`` ties everything together. ``FormationHub`` forms a Circle and hands its envelopes to a carrier. ``CircleChat`` is the chat of one active Circle, and a ``ChatStore`` keeps its messages.

`LanCarrier`, which finds other devices in the local network, is missing here: this reference is built on Linux, where it does not exist.

## Topics

### Start here

- ``ChatDevice``
- ``ActivationProgress``
- ``ChatDeviceError``

### Form a Circle

- ``FormationHub``
- ``EnvelopeDisposition``
- ``CodeOffer``
- ``CodeEvent``
- ``CodePairingError``

### Chat

- ``CircleChat``
- ``ChatState``
- ``ChatMessage``
- ``ChatPayload``

### Keep the messages

- ``ChatStore``
- ``ChatStoreChange``
- ``ChatArchive``
- ``CircleRecord``

### Several people on one computer

- ``ProfileRegistry``
- ``LocalProfile``
- ``OpenProfile``
- ``ProfileLock``
- ``ProfileError``

### Build a carrier

- ``Rendezvous``
- ``LanFrame``
- ``CarrierRoutes``
- ``EnvelopeMemory``
