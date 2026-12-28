import Foundation

/// Samples arrive from the realtime audio thread and leave on an actor: the lock is the
/// whole point, `feed` must never await.
public final class SampleBuffer: @unchecked Sendable {
    private let lock = NSLock()
    private var samples: [Float] = []

    public init() {}

    public func append(_ new: [Float]) { lock.withLock { samples.append(contentsOf: new) } }

    public func take(_ count: Int) -> [Float]? {
        lock.withLock { () -> [Float]? in
            guard samples.count >= count else { return nil }
            let chunk = Array(samples.prefix(count))
            samples.removeFirst(count)
            return chunk
        }
    }

    public func takeAll() -> [Float] {
        lock.withLock { () -> [Float] in
            let all = samples
            samples.removeAll(keepingCapacity: true)
            return all
        }
    }

    public func reset() { lock.withLock { samples.removeAll(keepingCapacity: true) } }
}
