// NSURLSession behind the Transport trait: the platform half of LLP 0057 §3.
//
// What this buys, none of which Rust should reimplement: TLS with the system
// certificate store, system and per-network proxy configuration, VPN
// awareness, HTTP/2 and /3, and connection pooling.
//
// THE CRITICAL DETAIL: NSURLSession follows redirects by default, and it must
// not. Redirect policy is Rust's (LLP 0059.000 §3.5), and — far more
// importantly — Rust re-checks the net.fetch grant on every hop. If the
// platform followed redirects internally, a grant for a.example would silently
// deliver a response from b.example, reintroducing exactly the redirect
// laundering the semantics layer exists to prevent. The delegate below refuses
// every redirect by completing with nil, so the 3xx comes back to Rust to
// decide on.
//
// @ref LLP 0057#3-the-boundary — the platform executes; it does not decide

#import <Foundation/Foundation.h>

#include <atomic>
#include <cstdlib>
#include <cstring>
#include <string>
#include <unistd.h>
#include <vector>

namespace {

char *dup_utf8(NSString *value) {
  if (value == nil) {
    return nullptr;
  }
  const char *raw = [value UTF8String];
  if (raw == nullptr) {
    return nullptr;
  }
  size_t len = std::strlen(raw);
  char *out = static_cast<char *>(std::malloc(len + 1));
  if (out != nullptr) {
    std::memcpy(out, raw, len + 1);
  }
  return out;
}

} // namespace

// A request body read from a file as it is sent (Exact patch 46): the Rust
// side's `BodyFile`, from which each attempt opens a reader at the first byte.
extern "C" {
void *ibex2_darwin_body_open(void *file);
long ibex2_darwin_body_read(void *reader, unsigned char *buffer, size_t length);
const char *ibex2_darwin_body_failure(void *reader);
void ibex2_darwin_body_close(void *reader);
void ibex2_darwin_body_free(void *file);
}

// One attempt's body: the input half of a bound stream pair, which URLSession
// reads, and a thread that copies the Rust reader's bytes into the output half.
// URLSession's own input stream, unlike an NSInputStream subclass, lets it read
// a reply that comes before the body has gone (a 413): it closes the stream and
// the copy stops. A reader that fails (the file shrank, the disk stalled, the
// request ended) fails the exchange with its words, unless a reply came first.
@class Ibex2Exchange;
@interface Ibex2FilePump : NSObject
- (NSInputStream *)startWithReader:(void *)reader exchange:(Ibex2Exchange *)exchange
                              task:(NSURLSessionTask *)task;
- (void)stop;
@end

// A transport's sessions. A collected exchange runs on `shared`, one session
// which pauses only the task whose reader falls behind, so every
// such exchange of the transport shares one connection pool, and HTTP/2
// multiplexes them on one connection an origin (Exact patch 49). Any other
// exchange leases one of up to four sessions of its own, whose delegate waits
// while its reader is behind; its connection pool survives the lease.
@interface Ibex2SessionPool : NSObject
@property(nonatomic, strong) NSCondition *condition;
@property(nonatomic, strong) NSMutableArray<NSURLSession *> *idle;
@property(nonatomic, assign) NSUInteger count;
@property(nonatomic, strong) NSURLSession *shared;
@end
@implementation Ibex2SessionPool
- (instancetype)init {
  if ((self = [super init])) { _condition = [[NSCondition alloc] init]; _idle = [NSMutableArray array]; }
  return self;
}
- (void)returnSession:(NSURLSession *)session {
  [self.condition lock];
  [self.idle addObject:session];
  [self.condition broadcast];
  [self.condition unlock];
}
- (void)dealloc {
  for (NSURLSession *session in _idle) [session finishTasksAndInvalidate];
  [_shared finishTasksAndInvalidate];
}
@end

// A task owns its exchange until completion; Rust independently retains the
// exchange until its body and cancellation registration are both gone. Every
// state access uses condition, including callbacks on the shared delegate queue.
@interface Ibex2Exchange : NSObject
@property(nonatomic, strong) NSCondition *condition;
@property(nonatomic, strong) NSMutableData *bytes;
// Where the reader's next bytes start in `bytes` (Exact patch 49).
@property(nonatomic, assign) NSUInteger offset;
// On the pool's `shared` session, whose delegate serves every collected
// exchange (Exact patch 49).
@property(nonatomic, assign) BOOL shared;
@property(nonatomic, assign) BOOL paused;
@property(nonatomic, strong) NSHTTPURLResponse *response;
@property(nonatomic, strong) NSString *failure;
@property(nonatomic, strong) NSURLSessionDataTask *task;
@property(nonatomic, assign) NSUInteger limit;
@property(nonatomic, assign) NSUInteger received;
@property(nonatomic, assign) BOOL finished;
@property(nonatomic, strong) Ibex2SessionPool *pool;
@property(nonatomic, strong) NSURLSession *session;
@property(nonatomic, strong) NSURLRequest *request;
@property(nonatomic, assign) BOOL nativeComplete;
@property(nonatomic, assign) int reused;
// The body's bytes the task has sent (`didSendBodyData`), and whether the
// task was leased and started, so a headers wait called again resumes it.
@property(nonatomic, assign) int64_t sent;
@property(nonatomic, assign) BOOL started;
// A file body's Rust side, freed with the exchange, and the pump of the
// attempt going out, stopped before the next one's starts (Exact patch 46).
@property(nonatomic, assign) void *bodyFile;
@property(nonatomic, strong) Ibex2FilePump *bodyPump;
// Read for as long as its caller holds it, on a session with no whole-exchange
// limit (Exact patch 48).
@property(nonatomic, assign) BOOL openEnded;
@end

@implementation Ibex2Exchange
- (instancetype)initWithLimit:(NSUInteger)limit {
  if ((self = [super init])) {
    _condition = [[NSCondition alloc] init];
    _bytes = [NSMutableData data];
    _limit = limit;
    _reused = -1;
  }
  return self;
}
- (void)dealloc {
  [_bodyPump stop];
  if (_bodyFile != nullptr) ibex2_darwin_body_free(_bodyFile);
}
// Caller holds condition. Recycle only after all old callbacks have finished.
// The exchange owns any buffered bytes independently of the pooled session.
- (void)recycle {
  if (self.nativeComplete && self.session != nil && !self.shared) {
    [self.pool returnSession:self.session];
    self.session = nil;
  }
}
// Caller holds condition. Error takes precedence over already buffered bytes.
- (void)finishWith:(NSString *)failure {
  if (!self.finished) {
    self.failure = failure;
    self.finished = YES;
    [self.condition broadcast];
  }
}
@end

// The bound pair's buffer and the copy's: what an attempt holds beside the
// Rust reader's two chunks.
static const NSUInteger Ibex2PumpBytes = 64 << 10;

// A limit no exchange reaches, about 32 years, for one that is to have none
// (Exact patch 48). It stays finite: Foundation keeps these intervals as
// doubles and converts them to timers.
static const NSTimeInterval Ibex2Unbounded = 1e9;

// The largest reply a collected exchange may have and run on the shared
// session: a plain request's ceiling (Exact patch 49). A larger one leases a
// session of its own.
static const size_t Ibex2SharedLimit = 64 << 20;

// Pause only this task at the high watermark, and resume below half. The
// shared delegate must stay free to deliver other replies while JS isn't reading.
static const NSUInteger Ibex2SharedAhead = 1 << 20;

@implementation Ibex2FilePump {
  std::atomic<bool> _stopped;
}
- (NSInputStream *)startWithReader:(void *)reader exchange:(Ibex2Exchange *)exchange
                              task:(NSURLSessionTask *)task {
  NSInputStream *input = nil;
  NSOutputStream *output = nil;
  [NSStream getBoundStreamsWithBufferSize:Ibex2PumpBytes inputStream:&input outputStream:&output];
  __weak Ibex2Exchange *weakExchange = exchange;
  __weak NSURLSessionTask *weakTask = task;
  NSThread *thread = [[NSThread alloc] initWithBlock:^{
    [output open];
    std::vector<unsigned char> chunk(Ibex2PumpBytes);
    long pending = 0, offset = 0;
    NSString *failure = nil;
    while (!self->_stopped.load()) {
      if (pending == 0) {
        long count = ibex2_darwin_body_read(reader, chunk.data(), chunk.size());
        if (count < 0) {
          const char *why = ibex2_darwin_body_failure(reader);
          failure = why == nullptr ? @"the file body could not be read" : @(why);
          break;
        }
        if (count == 0) break;
        pending = count;
        offset = 0;
      }
      // Never a write that would wait: a stop, or a stream no one reads, is
      // seen within a few milliseconds.
      if (!output.hasSpaceAvailable) {
        NSStreamStatus status = output.streamStatus;
        if (status == NSStreamStatusError || status == NSStreamStatusClosed) break;
        usleep(2000);
        continue;
      }
      NSInteger wrote = [output write:chunk.data() + offset maxLength:(NSUInteger)pending];
      if (wrote <= 0) break; // URLSession closed its half: a reply came, or the task ended.
      offset += wrote;
      pending -= wrote;
    }
    [output close];
    ibex2_darwin_body_close(reader);
    Ibex2Exchange *exchange = weakExchange;
    if (failure != nil && exchange != nil && !self->_stopped.load()) {
      [exchange.condition lock];
      BOOL answered = exchange.response != nil;
      if (!answered) [exchange finishWith:[NSString stringWithFormat:@"TypeError: Failed to fetch — %@", failure]];
      [exchange.condition unlock];
      if (!answered) [weakTask cancel];
    }
  }];
  thread.name = @"exact-body-pump";
  [thread start];
  return input;
}
- (void)stop { _stopped.store(true); }
@end

@interface Ibex2NoRedirect : NSObject <NSURLSessionDataDelegate>
@property(nonatomic, strong) NSMutableDictionary<NSNumber *, Ibex2Exchange *> *exchanges;
@property(nonatomic, strong) NSLock *lock;
@end

@implementation Ibex2NoRedirect
- (instancetype)init {
  if ((self = [super init])) {
    _exchanges = [NSMutableDictionary dictionary];
    _lock = [[NSLock alloc] init];
  }
  return self;
}
- (void)track:(Ibex2Exchange *)exchange for:(NSUInteger)identifier {
  [self.lock lock];
  self.exchanges[@(identifier)] = exchange;
  [self.lock unlock];
}
- (Ibex2Exchange *)exchangeFor:(NSUInteger)identifier {
  [self.lock lock];
  Ibex2Exchange *exchange = self.exchanges[@(identifier)];
  [self.lock unlock];
  return exchange;
}
- (void)URLSession:(NSURLSession *)session
              dataTask:(NSURLSessionDataTask *)dataTask
    didReceiveResponse:(NSURLResponse *)response
     completionHandler:(void (^)(NSURLSessionResponseDisposition))completionHandler {
  Ibex2Exchange *exchange = [self exchangeFor:dataTask.taskIdentifier];
  [exchange.condition lock];
  if (exchange == nil || exchange.finished) {
    [exchange.condition unlock];
    completionHandler(NSURLSessionResponseCancel);
    return;
  }
  BOOL isHTTP = [response isKindOfClass:[NSHTTPURLResponse class]];
  NSInteger status = isHTTP ? ((NSHTTPURLResponse *)response).statusCode : 0;
  // HEAD and null-body statuses describe a representation's length, not bytes
  // to receive. Enforce declared length only when the response has a body.
  BOOL hasBody = ![exchange.request.HTTPMethod isEqualToString:@"HEAD"] &&
      status >= 200 && status != 204 && status != 205 && status != 304;
  if (!isHTTP) {
    [exchange finishWith:@"TypeError: Failed to fetch — no response"];
  } else if (hasBody && response.expectedContentLength >= 0 &&
             (unsigned long long)response.expectedContentLength > exchange.limit) {
    exchange.response = (NSHTTPURLResponse *)response;
    [exchange finishWith:[NSString stringWithFormat:
        @"TypeError: Failed to fetch — response exceeded the %lu-byte limit",
        (unsigned long)exchange.limit]];
  } else {
    exchange.response = (NSHTTPURLResponse *)response;
    [exchange.condition broadcast];
  }
  BOOL failed = exchange.finished;
  [exchange.condition unlock];
  // Prefetch through the bounded handoff: small completed bodies return their
  // lease without forcing a consumer to read them first.
  completionHandler(failed ? NSURLSessionResponseCancel : NSURLSessionResponseAllow);
}
- (void)URLSession:(NSURLSession *)session
          dataTask:(NSURLSessionDataTask *)dataTask didReceiveData:(NSData *)data {
  Ibex2Exchange *exchange = [self exchangeFor:dataTask.taskIdentifier];
  [exchange.condition lock];
  if (exchange == nil || exchange.finished) {
    [exchange.condition unlock];
    return;
  }
  const NSUInteger capacity = 64 * 1024;
  if (data.length > exchange.limit - exchange.received) {
    [exchange finishWith:[NSString stringWithFormat:
        @"TypeError: Failed to fetch — response exceeded the %lu-byte limit",
        (unsigned long)exchange.limit]];
    [dataTask cancel];
  } else {
    exchange.received += data.length;
    // Pausing this task keeps a slow reader from blocking another task's callbacks.
    if (exchange.shared) {
      [exchange.bytes appendData:data];
      if (!exchange.paused && exchange.bytes.length - exchange.offset >= Ibex2SharedAhead) {
        exchange.paused = YES;
        [dataTask suspend];
      }
      [exchange.condition broadcast];
      [exchange.condition unlock];
      return;
    }
    NSUInteger offset = 0;
    while (offset < data.length && !exchange.finished) {
      while (exchange.bytes.length == capacity && !exchange.finished)
        [exchange.condition wait];
      if (exchange.finished) break;
      NSUInteger amount = MIN(data.length - offset, capacity - exchange.bytes.length);
      [exchange.bytes appendBytes:(const unsigned char *)data.bytes + offset length:amount];
      offset += amount;
      [exchange.condition broadcast];
    }
  }
  [exchange.condition unlock];
}
- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task
    didCompleteWithError:(NSError *)error {
  Ibex2Exchange *exchange = [self exchangeFor:task.taskIdentifier];
  [exchange.condition lock];
  NSString *failure = error == nil ? nil : [NSString stringWithFormat:
      @"TypeError: Failed to fetch — %@", error.localizedDescription];
  if (failure == nil && exchange.response == nil)
    failure = @"TypeError: Failed to fetch — no response";
  exchange.task = nil;
  [self.lock lock];
  [self.exchanges removeObjectForKey:@(task.taskIdentifier)];
  [self.lock unlock];
  exchange.nativeComplete = YES;
  [exchange recycle];
  // Publish EOF after the lease is returned, so sequential requests can reuse
  // the completed connection without racing the final delegate bookkeeping.
  [exchange finishWith:failure];
  [exchange.condition unlock];
}
// A file body's stream for each attempt, the first and any resend: URLSession
// ignores a streamed upload task's HTTPBodyStream and asks here. The attempt
// before is told to stop first (Exact patch 46).
- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task
    needNewBodyStream:(void (^)(NSInputStream *))completionHandler {
  Ibex2Exchange *exchange = [self exchangeFor:task.taskIdentifier];
  [exchange.condition lock];
  [exchange.bodyPump stop];
  exchange.bodyPump = nil;
  void *file = exchange.finished ? nullptr : exchange.bodyFile;
  [exchange.condition unlock];
  void *reader = file == nullptr ? nullptr : ibex2_darwin_body_open(file);
  Ibex2FilePump *pump = reader == nullptr ? nil : [[Ibex2FilePump alloc] init];
  NSInputStream *stream = [pump startWithReader:reader exchange:exchange task:task];
  [exchange.condition lock];
  exchange.bodyPump = pump;
  [exchange.condition unlock];
  completionHandler(stream);
}
// An upload's progress: the bytes written so far, which a headers wait that
// asked for them returns (Exact patch 23).
- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task
    didSendBodyData:(int64_t)bytesSent totalBytesSent:(int64_t)totalBytesSent
    totalBytesExpectedToSend:(int64_t)totalBytesExpectedToSend {
  Ibex2Exchange *exchange = [self exchangeFor:task.taskIdentifier];
  [exchange.condition lock];
  exchange.sent = totalBytesSent;
  [exchange.condition broadcast];
  [exchange.condition unlock];
}
- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task
    didFinishCollectingMetrics:(NSURLSessionTaskMetrics *)metrics {
  Ibex2Exchange *exchange = [self exchangeFor:task.taskIdentifier];
  NSURLSessionTaskTransactionMetrics *last = metrics.transactionMetrics.lastObject;
  [exchange.condition lock];
  if (last != nil) exchange.reused = last.reusedConnection ? 1 : 0;
  [exchange.condition unlock];
}
- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task
    willPerformHTTPRedirection:(NSHTTPURLResponse *)response
                    newRequest:(NSURLRequest *)request
             completionHandler:(void (^)(NSURLRequest *))completionHandler {
  completionHandler(nil);
}
@end

extern "C" {

/// Each runtime keeps up to four native sessions. A session is reused after
/// the previous native task finishes, preserving its platform connection pool.
/// Serial delegate queues preserve per-task callback order while the four
/// leases bound native callback concurrency and application handoff buffers.
/// @ref LLP 0057#3-the-boundary — pooling is the platform's job
static NSURLSession *new_session(BOOL open_ended, BOOL shared) {
  @autoreleasepool {
    NSURLSessionConfiguration *config =
        [NSURLSessionConfiguration ephemeralSessionConfiguration];

    // Ephemeral means "not on disk", NOT "no state". Apple still gives the
    // session a private in-memory cookie jar and URL cache, and sharing one
    // session across a runtime is exactly what makes them live long enough to
    // matter — with a session per request they were destroyed each time.
    //
    // Cookies are ambient authority the grant check cannot see: `net.fetch` is
    // granted per *origin*, while cookies are RFC 6265 *domain*-scoped, so a
    // module granted evil.example.com could set a cookie for example.com that
    // the platform then attaches to another module's request to
    // app.example.com. v1 has no credentials mode (LLP 0059.000 §3.5), so the
    // correct number of cookies is zero. Ibex 1 already did this
    // (src/engine/native_fetch_macos.mm).
    config.HTTPCookieAcceptPolicy = NSHTTPCookieAcceptPolicyNever;
    config.HTTPCookieStorage = nil;
    config.HTTPShouldSetCookies = NO;

    // The response cache goes for the same reason and one more: v1 has no
    // cache mode either, so a cached response is a result Rust's semantics
    // layer never decided to serve. It also keeps "did the connection get
    // reused" answerable — a URL cache answers a repeat request without any
    // connection at all, which would make the transport look fast for the
    // wrong reason.
    config.URLCache = nil;
    config.requestCachePolicy = NSURLRequestReloadIgnoringLocalCacheData;

    // An open-ended stream lasts as long as its caller holds it, so its
    // session has no whole-exchange limit (Exact patch 48). The limit is a
    // session's, not a task's: every other request goes on a session that
    // keeps URLSession's seven days.
    if (open_ended) config.timeoutIntervalForResource = Ibex2Unbounded;

    // URLSession runs a few HTTP/1.1 connections a host (six on macOS, four
    // on iOS) and queues the rest. On the shared session a reply the server
    // holds keeps its connection, so a read to that origin would wait behind
    // held ones that sessions of their own never queued it behind. Thirty-two
    // is more than exact2 runs at once on one transport (six workers, eight
    // launch preloads, eight prefetches); HTTP/2 still carries an origin's
    // exchanges on one connection (Exact patch 49).
    if (shared) config.HTTPMaximumConnectionsPerHost = 32;

    // One serial delegate per session. A leased session serves one exchange
    // at a time; the shared one serves many, each found by its task.
    Ibex2NoRedirect *delegate = [[Ibex2NoRedirect alloc] init];
    NSURLSession *session = [NSURLSession sessionWithConfiguration:config
                                                         delegate:delegate
                                                    delegateQueue:nil];
    return session;
  }
}

void *ibex2_darwin_session_create(void) {
  @autoreleasepool { return (__bridge_retained void *)[[Ibex2SessionPool alloc] init]; }
}

/// Report whether a session kept a cookie jar or a response cache.
///
/// Exists so `the_session_keeps_no_cookies_and_no_cache` can assert the
/// property instead of trusting the comment above it — the previous version of
/// that comment claimed "no cookie jar, no disk cache" while the session had
/// both in memory.
void ibex2_darwin_session_has_state(void *handle, int *out_cookies,
                                    int *out_cache) {
  *out_cookies = 0;
  *out_cache = 0;
  if (handle == nullptr) {
    return;
  }
  @autoreleasepool {
    NSURLSession *session = new_session(NO, NO);
    NSURLSessionConfiguration *config = session.configuration;
    [session finishTasksAndInvalidate];
    *out_cookies = (config.HTTPCookieStorage != nil ||
                    config.HTTPShouldSetCookies ||
                    config.HTTPCookieAcceptPolicy !=
                        NSHTTPCookieAcceptPolicyNever)
                       ? 1
                       : 0;
    *out_cache = (config.URLCache != nil) ? 1 : 0;
  }
}

/// Drop the transport's pool ownership. Outstanding exchanges retain the pool
/// independently, so dropping the transport cannot invalidate a live body.
void ibex2_darwin_session_destroy(void *handle) {
  if (handle == nullptr) {
    return;
  }
  @autoreleasepool {
    Ibex2SessionPool *pool = (__bridge_transfer Ibex2SessionPool *)handle;
    (void)pool;
  }
}

// Start without waiting, so Rust can register cancellation before waiting for
// headers. Inputs are copied by Foundation before this function returns.
void *ibex2_darwin_http_start(void *session_handle, const char *method,
    const char *url, const char *header_block, const unsigned char *body,
    size_t body_len, void *body_file, unsigned long long body_file_len,
    size_t max_body, double timeout_seconds, int open_ended, int collected,
    int speculative, char **out_error) {
  @autoreleasepool {
    *out_error = nullptr;
    NSURL *nsurl = [NSURL URLWithString:[NSString stringWithUTF8String:url]];
    Ibex2SessionPool *pool = (__bridge Ibex2SessionPool *)session_handle;
    if (nsurl == nil || pool == nil) {
      *out_error = dup_utf8(@"TypeError: Failed to fetch — invalid URL or session");
      if (body_file != nullptr) ibex2_darwin_body_free(body_file);
      return nullptr;
    }
    NSMutableURLRequest *request = [NSMutableURLRequest requestWithURL:nsurl];
    request.HTTPMethod = [NSString stringWithUTF8String:method];
    if (header_block != nullptr) {
      NSString *block = [NSString stringWithUTF8String:header_block];
      for (NSString *line in [block componentsSeparatedByString:@"\n"]) {
        NSRange colon = [line rangeOfString:@": "];
        if (colon.location == NSNotFound) continue;
        [request setValue:[line substringFromIndex:colon.location + colon.length]
            forHTTPHeaderField:[line substringToIndex:colon.location]];
      }
    }
    if (body_len > 0) request.HTTPBody = [NSData dataWithBytes:body length:body_len];
    // A file body streams from its reader with its length (Exact patch 46).
    if (body_file != nullptr)
      [request setValue:[NSString stringWithFormat:@"%llu", body_file_len]
          forHTTPHeaderField:@"Content-Length"];
    // An open-ended request (an event stream, a byte stream) is read for as
    // long as its caller holds it, and `timeoutInterval` ends a task after
    // that long without data, so it is lifted (Exact patch 48). Its wait for
    // the head goes with it: URLSession holds a response back until its first
    // body bytes or its end (content sniffing), so a stream whose server
    // answers and then waits shows no head until it sends.
    if (timeout_seconds > 0) request.timeoutInterval = timeout_seconds;
    else if (open_ended) request.timeoutInterval = Ibex2Unbounded;
    // Low Data Mode refuses a request nobody has asked for yet (Exact patch 37).
    if (speculative) request.allowsConstrainedNetworkAccess = NO;
    Ibex2Exchange *exchange = [[Ibex2Exchange alloc] initWithLimit:max_body];
    exchange.pool = pool;
    exchange.request = request;
    exchange.bodyFile = body_file;
    exchange.openEnded = open_ended != 0;
    exchange.shared = collected && !exchange.openEnded && max_body <= Ibex2SharedLimit;
    // Rust installs cancellation before resume, including an already aborted signal.
    return (__bridge_retained void *)exchange;
  }
}
// `inout_sent`, when not null, is the body's bytes sent as the caller last saw
// them: a change before the headers returns 2 with the bytes sent now, so the
// caller can report an upload's progress and call again (Exact patch 23).
int ibex2_darwin_http_headers(void *handle, int *out_status,
    char **out_headers, char **out_error, int64_t *inout_sent) {
  @autoreleasepool {
    Ibex2Exchange *exchange = (__bridge Ibex2Exchange *)handle;
    *out_headers = nullptr;
    *out_error = nullptr;
    [exchange.condition lock];
    BOOL started = exchange.started;
    exchange.started = YES;
    [exchange.condition unlock];
    NSURLSession *session = nil;
    if (!started && exchange.shared) {
      Ibex2SessionPool *pool = exchange.pool;
      [pool.condition lock];
      if (pool.shared == nil) pool.shared = new_session(NO, YES);
      session = pool.shared;
      [pool.condition unlock];
    }
    while (!started && session == nil) {
      [exchange.condition lock];
      BOOL aborted = exchange.finished;
      [exchange.condition unlock];
      if (aborted) break;
      Ibex2SessionPool *pool = exchange.pool;
      [pool.condition lock];
      // An idle session of the exchange's kind (Exact patch 48); at the four,
      // one of the other kind gives up its place.
      BOOL open = exchange.openEnded;
      NSUInteger kind = [pool.idle indexOfObjectPassingTest:^BOOL(NSURLSession *idle, NSUInteger, BOOL *) {
        return (idle.configuration.timeoutIntervalForResource >= Ibex2Unbounded) == open;
      }];
      if (kind != NSNotFound) {
        session = pool.idle[kind];
        [pool.idle removeObjectAtIndex:kind];
      } else if (pool.count < 4 || pool.idle.count != 0) {
        if (pool.count < 4) pool.count++;
        else {
          [pool.idle.lastObject finishTasksAndInvalidate];
          [pool.idle removeLastObject];
        }
        [pool.condition unlock];
        session = new_session(open, NO);
        continue;
      } else {
        // Timed wait also closes the check/wait race with cancellation.
        [pool.condition waitUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.05]];
      }
      [pool.condition unlock];
    }
    [exchange.condition lock];
    if (!started && !exchange.finished) {
      exchange.session = session;
      exchange.task = exchange.bodyFile != nullptr
          ? [session uploadTaskWithStreamedRequest:exchange.request]
          : [session dataTaskWithRequest:exchange.request];
      [(Ibex2NoRedirect *)session.delegate track:exchange for:exchange.task.taskIdentifier];
      [exchange.task resume];
    } else if (!started) {
      if (session != nil && !exchange.shared) [exchange.pool returnSession:session];
      exchange.nativeComplete = YES;
    }

    while (exchange.response == nil && !exchange.finished &&
           (inout_sent == nullptr || exchange.sent == *inout_sent))
      [exchange.condition wait];
    if (exchange.response == nil && !exchange.finished) {
      *inout_sent = exchange.sent;
      [exchange.condition unlock];
      return 2;
    }
    // The bytes sent when the head came, which are fewer than the body's if
    // the server answered before reading it all (Exact patch 46).
    if (inout_sent != nullptr) *inout_sent = exchange.sent;
    // A head that arrived is handed back with a failure too (Exact patch 31).
    if (exchange.response != nil) {
      *out_status = (int)exchange.response.statusCode;
      NSMutableString *headers = [NSMutableString string];
      [exchange.response.allHeaderFields enumerateKeysAndObjectsUsingBlock:
          ^(id key, id value, BOOL *) { [headers appendFormat:@"%@: %@\n", key, value]; }];
      *out_headers = dup_utf8(headers);
    }
    if (exchange.failure != nil) {
      *out_error = dup_utf8(exchange.failure);
      [exchange.condition unlock];
      return 1;
    }
    [exchange.condition unlock];
    return 0;
  }
}
int ibex2_darwin_http_read(void *handle, unsigned char *output, size_t capacity,
    size_t *out_length, char **out_error, int *out_reused) {
  @autoreleasepool {
    Ibex2Exchange *exchange = (__bridge Ibex2Exchange *)handle;
    *out_length = 0;
    *out_error = nullptr;
    [exchange.condition lock];
    while (exchange.bytes.length == exchange.offset && !exchange.finished)
      [exchange.condition wait];
    *out_reused = exchange.reused;
    if (exchange.failure != nil) {
      *out_error = dup_utf8(exchange.failure);
      [exchange.condition unlock];
      return 1;
    }
    size_t count = MIN(capacity, exchange.bytes.length - exchange.offset);
    if (count != 0) {
      std::memcpy(output, (const unsigned char *)exchange.bytes.bytes + exchange.offset, count);
      exchange.offset += count;
      // Taken bytes are dropped once they are at least half the buffer, so a
      // reply on the shared session is moved a bounded number of times, not
      // once a read; a leased exchange's 64 KiB are dropped at once, which
      // its waiting delegate counts on.
      if (!exchange.shared || exchange.offset * 2 >= exchange.bytes.length) {
        [exchange.bytes replaceBytesInRange:NSMakeRange(0, exchange.offset) withBytes:nullptr length:0];
        exchange.offset = 0;
      }
    }
    if (exchange.paused && exchange.bytes.length - exchange.offset < Ibex2SharedAhead / 2) {
      exchange.paused = NO;
      if (!exchange.finished) [exchange.task resume];
    }
    *out_length = count;
    [exchange.condition broadcast];
    [exchange.condition unlock];
    return 0;
  }
}
void ibex2_darwin_http_cancel(void *handle) {
  @autoreleasepool {
    Ibex2Exchange *exchange = (__bridge Ibex2Exchange *)handle;
    [exchange.condition lock];
    if (!exchange.finished) {
      [exchange finishWith:@"AbortError: The operation was aborted"];
      [exchange.bytes setLength:0];
      exchange.offset = 0;
      [exchange.task cancel];
    }
    [exchange.condition unlock];
    [exchange.pool.condition lock];
    [exchange.pool.condition broadcast];
    [exchange.pool.condition unlock];
  }
}
void ibex2_darwin_http_release(void *handle) {
  @autoreleasepool {
    Ibex2Exchange *exchange = (__bridge_transfer Ibex2Exchange *)handle;
    (void)exchange;
  }
}
void ibex2_darwin_free(void *value) { std::free(value); }
} // extern "C"
