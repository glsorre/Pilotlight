import SwiftUI

struct ContentView: View {
    @State private var name = ""

    var body: some View {
        VStack(spacing: 12) {
            TextField("Your name", text: $name)
                .textFieldStyle(.roundedBorder)
            Text(greet(name: name))
                .font(.title2)
        }
        .padding()
        .frame(minWidth: 320, minHeight: 160)
    }
}
